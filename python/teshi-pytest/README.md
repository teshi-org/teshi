# Teshi pytest runner

Run all scenarios selected for one external Teshi rule in one pytest invocation.
Python 3.10+ and pytest 8 or 9 are supported. From the Teshi checkout, use
the Python interpreter of the project under test.

```sh
python -m pip install './python/teshi-pytest[bdd,parallel]'
```

The base package supports regular pytest functions. The `bdd` extra installs
pytest-bdd 9 for automatic discovery and step events. The `parallel` extra
installs pytest-xdist for local workers.

## Project setup

Add one rule to the project's `teshi.toml`. Use the virtual environment's
Python path for `cmd` if the shell running Teshi has a different interpreter.

```toml
[[runners]]
name = "pytest"
cmd = "python"
args = ["-m", "teshi_pytest", "tests"]
cwd = "."
[runners.match]
paths = ["features/**/*.feature"]
```

Run `teshi run features --explain` to check routing. Run
`teshi run features --progress --report results.json` to execute the selection.
Each invocation starts a new pytest session. Separate rules run sequentially,
even if both launch Python.

## Binding tests

For pytest-bdd, keep the normal scenario declarations and step definitions.
For example, save the following feature in `features/cart.feature`.

```gherkin
Feature: Cart
  Scenario: Removing the last item empties the cart
    Given a cart with one item
    When I remove the item
    Then the cart has no items
```

In `tests/test_cart.py` use the pytest-bdd decorators.

```python
from pytest_bdd import given, scenarios, then, when

scenarios("../features/cart.feature")


@given("a cart with one item", target_fixture="cart")
def new_cart():
    return ["book"]


@when("I remove the item")
def remove(cart):
    cart.pop()


@then("the cart has no items")
def empty(cart):
    assert not cart
```

For plain pytest, use a marker on the test to supply the project-relative
feature path and exact scenario name. Plain tests produce case results only.

```python
import pytest


@pytest.mark.teshi("features/cart.feature", "Removing the last item empties the cart")
def test_empty_cart():
    cart = ["book"]
    cart.pop()
    assert not cart
```

Choose one binding approach per test. The runner deselects unrelated items
after pytest collection. Keep scenario names unique within each feature.
All collected items sharing a binding, including outline rows, contribute to one
case result after teardown. A failure takes precedence over a skip, and a skip
takes precedence over a pass. A missing binding or incomplete case fails.

Point the runner at the full test suite. Filters such as `-k`, `-m` and
`--deselect` can remove collected rows, including through `PYTEST_ADDOPTS`.
If only some rows run, the case fails with a count of completed items.
The runner rejects `--setup-only` and `--setup-plan` before collection.
If pytest exits unsuccessfully after all cases pass, the run and its replay
are marked failed while the individual case results are preserved.

The runner suppresses raw console output. For each case, it reports the phase
and exception type of the first failure it receives, even if teardown also
fails. Run pytest directly for a full traceback. Keep secrets out of scenario
names and step text, which appear in Teshi evidence.

## Session reuse and parallelism

Use a session fixture for login or expensive read-only resources. Keep mutable
data local to each test. Tests that exercise authentication itself should
perform their own login.

```python
@pytest.fixture(scope="session")
def api_client():
    with authenticated_client() as client:
        yield client
```

The default command uses pytest's normal serial behavior. To distribute
independent items, replace the rule's arguments with the following line.

```toml
args = ["-m", "teshi_pytest", "-n", "4", "tests"]
```

Each worker collects the suite once and has its own session fixtures. Four
workers can therefore perform four logins. Use separate accounts or isolated
data per worker. For tests sharing exclusive resources, route a disjoint
selection to a serial rule. Avoid project-wide `-n` settings in pytest
`addopts` if any rules require serial execution.

Steps within a pytest-bdd item retain their order. Serial runs emit steps
immediately. With xdist the controller receives each item's steps in its
pytest phase report, so they appear together when the phase completes.
Different cases may finish out of order. Parameterized items may run on
different workers. Use the default xdist load scheduler, which runs each
item once. Replication modes such as `--dist=each` are unsupported.

## Verification

From the repository root with both extras installed, run the following commands.
The native CLI tests exercise three features, 87 cases and 635 step pairs,
including a session fixture counter and the persisted evidence manifest.

```sh
cargo build --locked -p teshi-cli
TESHI_BIN="$PWD/target/debug/teshi" python -m pytest -q python/teshi-pytest/tests
TESHI_BIN="$PWD/target/debug/teshi" TESHI_STEP_DELAY=0.02 python -m pytest -q python/teshi-pytest/tests -k test_teshi_batch --durations=2
```
