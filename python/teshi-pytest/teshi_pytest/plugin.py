"""Collection and execution hooks shared by serial pytest and local xdist workers."""

from collections import defaultdict
from pathlib import Path

import pytest


def pytest_configure(config):
    config.addinivalue_line(
        "markers", "teshi(feature, scenario): bind a test to a Teshi scenario"
    )
    if hasattr(config, "workerinput") and "teshi" in config.workerinput:
        config.pluginmanager.register(Selection(config.workerinput["teshi"]))


def binding(item, root):
    mark = item.get_closest_marker("teshi")
    if mark:
        if len(mark.args) != 2 or not all(isinstance(arg, str) for arg in mark.args):
            raise pytest.UsageError("teshi requires a feature path and scenario name")
        feature, name = mark.args
        return (root / feature).resolve(), name
    if not isinstance(item, pytest.Function):
        return None
    try:
        from pytest_bdd.scenario import scenario_wrapper_template_registry
    except ImportError:
        return None
    template = scenario_wrapper_template_registry.get(
        getattr(item.obj, "__func__", item.obj)
    )
    if template is not None:
        return Path(template.feature.filename).resolve(), template.name
    return None


class Selection:
    def __init__(self, request, emit=None):
        self.root = Path(request.get("meta", {}).get("project_root", "."))
        self.selected = {}
        for case in request["cases"]:
            key = (self.root / case["feature_path"]).resolve(), case["scenario"]
            if key in self.selected:
                raise pytest.UsageError(
                    "Duplicate scenario name within the same feature"
                )
            self.selected[key] = case["id"]
        self.emit = emit
        # Other collection hooks may rename items or insert unbound ones.
        self.binding_key = pytest.StashKey[tuple[str, int, int]]()
        self.pending = []
        self.active = None

    # Bind the full collected group before pytest applies -k, -m or --deselect.
    # Each worker must report the original count even if only one row survives.
    @pytest.hookimpl(tryfirst=True)
    def pytest_collection_modifyitems(self, config, items):
        groups = defaultdict(list)
        selected = []
        deselected = []
        for item in items:
            case_id = self.selected.get(binding(item, self.root))
            if case_id is None:
                deselected.append(item)
            else:
                groups[case_id].append(item)
                selected.append(item)
        for case_id, group in groups.items():
            for index, item in enumerate(group, 1):
                item.stash[self.binding_key] = case_id, index, len(group)
        items[:] = selected
        if deselected:
            config.hook.pytest_deselected(items=deselected)

    def event(self, item, kind, **fields):
        if self.emit:
            self.emit(item.stash[self.binding_key][0], kind, **fields)
        else:
            # The controller alone owns stdout. xdist transports these records
            # on the phase report, preserving order within each pytest item.
            self.pending.append((kind, fields))

    @pytest.hookimpl(tryfirst=True)
    def pytest_runtest_protocol(self, item):
        if self.emit and self.binding_key in item.stash:
            self.emit(item.stash[self.binding_key][0], "start_case")

    @pytest.hookimpl(wrapper=True)
    def pytest_runtest_makereport(self, item, call):
        report = yield
        if self.binding_key not in item.stash:
            return report
        # Wait for pytest to classify exceptions, including skips and xfails.
        if self.active is not None and report.when == "call":
            self.finish(item, "skipped" if report.skipped else "failed")
        # Forward only the exception type. Messages and reprs can contain secrets.
        error = call.excinfo.typename if call.excinfo else None
        report.teshi = (*item.stash[self.binding_key], self.pending, error)
        self.pending = []
        return report

    def start(self, item, step):
        if self.binding_key not in item.stash:
            return
        case_id, index, _count = item.stash[self.binding_key]
        step_id = f"{case_id}:L{step.line_number}"
        if index > 1:
            step_id = f"{case_id}:example-{index}:L{step.line_number}"
        self.active = step_id
        self.event(item, "start_step", step_id=step_id, text=step.name)

    def finish(self, item, status):
        if self.active is None:
            return
        self.event(item, "end_step", step_id=self.active, status=status)
        self.active = None

    @pytest.hookimpl(optionalhook=True)
    def pytest_bdd_before_step(self, request, step):
        self.start(request.node, step)

    @pytest.hookimpl(optionalhook=True)
    def pytest_bdd_after_step(self, request):
        self.finish(request.node, "passed")

    @pytest.hookimpl(optionalhook=True)
    def pytest_bdd_step_func_lookup_error(self, request, step):
        self.start(request.node, step)
