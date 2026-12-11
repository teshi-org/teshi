#!/usr/bin/env python3
"""Generate configurable-scale, high-complexity Gherkin projects for teshi Explore perf testing.

Extreme fixture shapes exercised here:
- multi-level nested module trees (``modules/org-*/domain-*/.../module-*/``),
- a deeply branching ``deep/`` hierarchy with tagged features at *every* level,
  very long ASCII+CJK leaf names, and an optional cyclic symlink,
- tags on 100% of parseable/draft ``.feature`` files drawn from a large
  deterministic global tag pool (incl. CJK and ``@teshi-tp-*`` namespaces),
- unicode-wide (CJK/emoji/combining marks) and multi-Rule/Examples stress files,
- rich ``run.json`` replay manifests with per-run case entries,
- heavy git dirty state: modified / untracked / deleted tracked features and a
  large deleted-scenarios diff in the mega stress file.
"""

import argparse
import json
import re
import shutil
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path


@dataclass(frozen=True)
class ScaleProfile:
    modules: int
    files_per_module: int
    flat_files: int
    flat_noise_files: int
    large_scenarios: int
    heavy_table_rows: int
    history_runs: int
    dirty_modified: int
    # --- new dimensions ---
    module_nesting_depth: int
    deep_depth: int
    deep_branches: int
    deep_files_per_level: int
    tag_pool_size: int
    tags_per_feature: int
    dirty_deleted: int
    dirty_untracked: int
    history_cases_per_run: int


PRESETS: dict[str, ScaleProfile] = {
    "medium": ScaleProfile(
        modules=20,
        files_per_module=12,
        flat_files=1000,
        flat_noise_files=500,
        large_scenarios=600,
        heavy_table_rows=60,
        history_runs=150,
        dirty_modified=15,
        module_nesting_depth=3,
        deep_depth=16,
        deep_branches=3,
        deep_files_per_level=4,
        tag_pool_size=120,
        tags_per_feature=8,
        dirty_deleted=8,
        dirty_untracked=10,
        history_cases_per_run=25,
    ),
    "large": ScaleProfile(
        modules=50,
        files_per_module=20,
        flat_files=4000,
        flat_noise_files=2000,
        large_scenarios=2000,
        heavy_table_rows=150,
        history_runs=500,
        dirty_modified=50,
        module_nesting_depth=4,
        deep_depth=20,
        deep_branches=4,
        deep_files_per_level=8,
        tag_pool_size=300,
        tags_per_feature=12,
        dirty_deleted=25,
        dirty_untracked=30,
        history_cases_per_run=60,
    ),
    "xlarge": ScaleProfile(
        modules=100,
        files_per_module=30,
        flat_files=10000,
        flat_noise_files=5000,
        large_scenarios=5000,
        heavy_table_rows=300,
        history_runs=1000,
        dirty_modified=100,
        module_nesting_depth=5,
        deep_depth=25,
        deep_branches=5,
        deep_files_per_level=12,
        tag_pool_size=600,
        tags_per_feature=16,
        dirty_deleted=60,
        dirty_untracked=80,
        history_cases_per_run=120,
    ),
    "extreme": ScaleProfile(
        modules=150,
        files_per_module=40,
        flat_files=15000,
        flat_noise_files=8000,
        large_scenarios=8000,
        heavy_table_rows=500,
        history_runs=1500,
        dirty_modified=150,
        module_nesting_depth=6,
        deep_depth=28,
        deep_branches=6,
        deep_files_per_level=16,
        tag_pool_size=1000,
        tags_per_feature=24,
        dirty_deleted=100,
        dirty_untracked=120,
        history_cases_per_run=200,
    ),
}

# Directory-name namespaces for nested modules.
MODULE_NESTING_NAMES = ["org", "domain", "svc", "team", "unit", "cell"]
# Depths at which the deep spine spawns side branches.
DEEP_BRANCH_LEVELS = (2, 5, 9)
DEEP_BRANCH_DEPTH = 5

_TAG_NAMESPACES = ["domain", "team", "svc", "env", "release", "owner", "cap", "中文标签"]


def build_tag_pool(size: int) -> list[str]:
    """Deterministic global tag pool spanning several namespaces."""
    pool: list[str] = []
    per = max(1, size // len(_TAG_NAMESPACES))
    for ns in _TAG_NAMESPACES:
        for k in range(per):
            pool.append(f"@{ns}-{k:03d}")
    i = 0
    while len(pool) < max(size, 8):
        pool.append(f"@teshi-tp-TP-{i:04d}")
        i += 1
    return pool[: max(size, 8)]


def pick_tags(pool: list[str], seed: int, count: int) -> list[str]:
    """Deterministically pick `count` distinct tags for one file."""
    picked: dict[str, None] = {}
    step = 7 + (seed % 5)
    start = (seed * 37) % len(pool)
    j = 0
    while len(picked) < min(count, len(pool)) and j < len(pool) * 2:
        tag = pool[(start + j * step) % len(pool)]
        picked.setdefault(tag, None)
        j += 1
    return list(picked.keys())


def tag_line(pool: list[str], seed: int, count: int) -> str:
    return " ".join(pick_tags(pool, seed, count)) + "\n"


def realistic_feature_content(module: int, file_idx: int, feature_tags: str = "") -> str:
    team_tag = f"@team-{module % 6}"
    priority_tag = f"@p{file_idx % 3}"
    header = feature_tags
    header += f"@auth @regression {team_tag} {priority_tag} @teshi-tp-TP-{module:02d}{file_idx:02d}\n"
    parts = [
        header,
        f"Feature: 模块 {module} · 服务 {file_idx} 的用户行为\n\n"
        "  作为系统用户，我希望跨模块功能按照业务规则运行，\n"
        "  保证端到端流程的可靠性与可追溯性。\n\n"
        "  Background:\n"
        "    Given 测试环境与基础依赖服务已就绪\n"
        "    And 当前租户配额处于正常可用状态\n",
    ]
    for rule in range(3):
        parts.append(
            f"\n  @rule{rule} @critical\n"
            f"  Rule: 规则 {rule} — {module}.{file_idx} 的核心约束\n"
            "    Background:\n"
            f"      Given 规则 {rule} 的前置开关已开启\n"
        )
        for scenario in range(3):
            idx = rule * 10 + scenario
            parts.append(
                f"\n    @smoke @scenario{idx} @teshi-tp-TP-{module:02d}{file_idx:02d}-{idx}\n"
                f"    Scenario: 场景 {idx} — 用户完成 {module}-{file_idx}-{idx} 🚀\n"
                "      # 注释行，模拟真实文档习惯\n"
                "      Given 用户已经登录系统并完成初始化配置\n"
                f"      When 用户触发操作 {idx} 并等待结果返回\n"
                "      Then 系统应当返回正确结果并记录审计日志\n"
            )
            if scenario == 0:
                parts.append(
                    "      And 校验以下内容：\n"
                    '        """\n'
                    '        {\n'
                    f'          "module": {module},\n'
                    f'          "file": {file_idx},\n'
                    '          "说明": "中文文档字符串与多行 JSON 载荷"\n'
                    '        }\n'
                    '        """\n'
                )
        parts.append(
            f"\n    @outline\n"
            f"    Scenario Outline: 规则 {rule} 的参数化场景\n"
            "      Given 参数 <param> 已配置\n"
            "      When 执行 <action>\n"
            "      Then 得到 <expected>\n"
            "\n    @examples @fast\n"
            "    Examples: 参数表\n"
            "      | param | action | expected |\n"
            "      | p1    | run    | ok       |\n"
            "      | p2    | stop   | done     |\n"
        )
    return "".join(parts)


def mega_flat_feature_content(idx: int, feature_tags: str = "") -> str:
    """Compact but realistic feature for a massive flat subdirectory."""
    domain = f"domain-{idx % 10}"
    header = feature_tags if feature_tags else f"@flat @{domain} @p{idx % 4} @regression\n"
    return (
        header
        + f"Feature: 海量单目录子功能 {idx:05d} — {domain} 链路校验\n\n"
        "  Background:\n"
        "    Given 服务网关已初始化\n\n"
        f"  @smoke @case-{idx % 20}\n"
        f"  Scenario: 正常路径 {idx:05d}\n"
        f"    Given 请求参数 {idx:05d} 合法\n"
        "    When 提交到处理队列\n"
        "    Then 状态变更为已完成\n\n"
        f"  @edge @negative\n"
        f"  Scenario: 异常幂等重试 {idx:05d}\n"
        f"    Given 携带重复幂等键 key-{idx:05d}\n"
        "    When 并发重放两次请求\n"
        "    Then 仅产生一条有效记录\n"
    )


def large_feature_content(scenario_count: int, feature_tags: str = "") -> str:
    parts = [
        feature_tags if feature_tags else "@large @stress @regression @team-core\n",
        f"Feature: 大规模单文件压力测试（{scenario_count} Scenarios + Rules + 长步骤）\n\n"
        "  用于手工验证 Scenarios 面板视口裁剪、横向宽度、标签过滤与 Steps 滚动性能。\n\n"
        "  Background:\n"
        "    Given 全局压力测试夹具与 Mock 网关已启动\n",
    ]
    rule_count = 10 if scenario_count >= 1000 else 6
    per_rule = max(1, scenario_count // rule_count)
    for r in range(rule_count):
        parts.append(
            f"\n  @rule-stress-{r} @critical\n"
            f"  Rule: 压力分组 {r} — 涵盖长标题、Unicode 与高频标签组合\n"
        )
        for j in range(per_rule):
            i = r * per_rule + j
            tag = "@smoke" if i % 2 == 0 else "@slow"
            extra = "@critical" if i % 5 == 0 else "@normal"
            tp = f"@teshi-tp-TP-STRESS-{i:04d}"
            parts.append(
                f"\n    {tag} {extra} {tp} @case{i:04d}\n"
                f"    Scenario: 压力场景 {i:04d} — 超长中英文混合标题用于测试宽行裁剪与横向滚动条响应 [Batch-{r}/Item-{j}]\n"
                f"      Given 前置条件 {i:04d} 已就绪且携带上下文参数\n"
                f"      When 执行核心业务步骤 {i:04d} 并等待异步回调确认\n"
                f"      Then 校验结果 {i:04d} 符合预期且无脏数据残留\n"
            )
    return "".join(parts)


def heavy_steps_feature_content(table_rows: int, feature_tags: str = "") -> str:
    """Single feature with huge DataTable, large Examples, and long DocStrings."""
    parts = [
        feature_tags if feature_tags else "@heavy-steps @datatable @docstring @p0\n",
        f"Feature: 超长步骤与大表格/大载荷专项测试（{table_rows} 行表格）\n\n"
        "  用于压测 Steps 面板渲染、高亮与折叠展开。\n\n"
        "  @smoke @huge-table\n"
        f"  Scenario: 包含 {table_rows} 行 DataTable 与多行 JSON DocString 的复杂场景\n"
        f"    Given 批量导入如下 {table_rows} 条账户配置数据：\n"
        "      | account_id | region | tier | currency | daily_limit | status |\n",
    ]
    for i in range(table_rows):
        parts.append(
            f"      | acc_{i:04d} | cn-east-{(i % 3) + 1} | vip_{i % 5} | CNY | {(i + 1) * 1000} | active |\n"
        )
    parts.append("    When 调用批量风控校验接口并附带完整规则快照：\n      \"\"\"json\n      {\n        \"rules\": [\n")
    doc_rules = max(35, table_rows // 2)
    for i in range(doc_rules):
        comma = "," if i < doc_rules - 1 else ""
        parts.append(f'          {{ "id": "R-{i:03d}", "threshold": {i * 10}, "desc": "风控规则 {i}" }}{comma}\n')
    parts.append(
        "        ]\n      }\n      \"\"\"\n"
        f"    Then 所有 {table_rows} 条账户配置均校验通过\n\n"
        "  @outline @huge-examples\n"
        f"  Scenario Outline: {table_rows} 组参数的 Scenario Outline 矩阵\n"
        "    Given 渠道 <channel> 在区域 <region> 启用\n"
        "    When 发起金额为 <amount> 的结算请求\n"
        "    Then 返回状态码 <code>\n\n"
        "    Examples: 全渠道参数矩阵\n"
        "      | channel | region | amount | code |\n"
    )
    for i in range(table_rows):
        parts.append(f"      | ch_{i % 8} | reg_{i % 5} | {(i + 1) * 100} | 200 |\n")
    return "".join(parts)


def unicode_wide_feature_content() -> str:
    """CJK + emoji (ZWJ / skin-tone) + combining marks in long titles/steps."""
    emoji_zwj = "👨‍👩‍👧‍👦"  # family (ZWJ sequence)
    emoji_skin = "👍🏽"  # thumbs up, medium skin tone
    combining = "e\u0301\u0301\u0301"  # e + combining acute marks
    parts = [
        "@unicode-wide @stress @中文标签-007 @teshi-tp-TP-UNI-0001\n",
        f"Feature: 宽字符压力 — {emoji_zwj} {emoji_skin} {combining} 混合标题渲染\n\n"
        "  Background:\n"
        "    Given 渲染管线已处理 '🇨🇳🇯🇵🇺🇸' 国旗序列\n",
    ]
    for i in range(40):
        title = (
            f"宽字符场景 {i:03d} — 超长中英文日本語한국어标题 {emoji_zwj}{emoji_skin} "
            f"{combining} ñéö übung 🚀💯🌍 压力行宽裁剪测试 [批次-{i % 7}]"
        )
        parts.append(
            f"\n  @smoke @unicode-{i % 5} @teshi-tp-TP-UNI-{i:04d}\n"
            f"  Scenario: {title}\n"
            f"    Given 前置步骤包含 '👨‍💻 开发者🏽' 与 combining '{combining}' 字符\n"
            f"    When 触发带有 '中文·English·日本語' 混排参数 {i} 的操作\n"
            f"    Then 校验 '🏆🎖️🥇' 徽章与宽行截断结果一致且宽度计算 {i:04d} 正确\n"
        )
    return "".join(parts)


def multi_rule_examples_feature_content(rule_count: int = 30) -> str:
    """Many Rules each owning tagged Examples tables (tag inheritance stress)."""
    parts = [
        "@multi-rule @examples-stress @regression\n",
        f"Feature: 多 Rule 多 Examples 矩阵压力（{rule_count} Rules × 3 Examples）\n\n"
        "  Background:\n"
        "    Given 规则引擎已加载全部矩阵\n",
    ]
    for r in range(rule_count):
        parts.append(
            f"\n  @rule-mr-{r:02d} @critical @中文标签-{r % 8:03d}\n"
            f"  Rule: 矩阵规则 {r:02d} — 携带独立 Examples 标签组\n"
        )
        for e in range(3):
            parts.append(
                f"\n    @outline @matrix-{e}\n"
                f"    Scenario Outline: 规则 {r:02d} 的参数矩阵 {e}\n"
                "      Given 渠道 <channel>\n"
                "      When 金额 <amount>\n"
                "      Then 返回 <code>\n"
                f"\n    @examples @ex-{r:02d}-{e} @teshi-tp-TP-MR-{r:02d}{e}\n"
                "    Examples: 矩阵参数\n"
                "      | channel | amount | code |\n"
                "      | ch-1    | 100    | 200  |\n"
                "      | ch-2    | 200    | 201  |\n"
            )
    return "".join(parts)


def truncate_trailing_scenarios(content: str, count: int) -> str:
    """Drop the last `count` scenario blocks (each starts a line with 4 spaces + tag)."""
    if count <= 0:
        return content
    starts = [m.start() for m in re.finditer(r"\n    @(?:smoke|slow) ", content)]
    if len(starts) <= count:
        return content
    return content[: starts[-count]]


def module_dir(target: Path, module_idx: int, nesting_depth: int) -> Path:
    parts = [target, "modules"]
    for lvl in range(nesting_depth):
        name = MODULE_NESTING_NAMES[lvl % len(MODULE_NESTING_NAMES)]
        parts.append(f"{name}-{(module_idx // 4**lvl) % 4:02d}")
    parts.append(f"module-{module_idx:03d}")
    path = Path(*parts)
    path.mkdir(parents=True, exist_ok=True)
    return path


def generate_project(
    target_dir: Path,
    profile: ScaleProfile,
    with_git: bool = True,
    symlink_loop: bool = True,
) -> dict[str, int | float]:
    t0 = time.perf_counter()
    if target_dir.exists():
        shutil.rmtree(target_dir)
    target_dir.mkdir(parents=True, exist_ok=True)

    pool = build_tag_pool(profile.tag_pool_size)

    # 1. Nested modules x structured features + noise files, all tagged.
    module_dirs: list[Path] = []
    for d in range(profile.modules):
        mod_dir = module_dir(target_dir, d, profile.module_nesting_depth)
        module_dirs.append(mod_dir)
        for f in range(profile.files_per_module):
            seed = d * 1000 + f
            (mod_dir / f"feature-{f:03d}.feature").write_text(
                realistic_feature_content(
                    d % 100, f, tag_line(pool, seed, profile.tags_per_feature)
                ),
                encoding="utf-8",
            )
            (mod_dir / f"notes-{f:03d}.md").write_text(
                f"# Module {d} Note {f}\n", encoding="utf-8"
            )

    # 2. Single hot subdirectory with massive flat .feature + noise files.
    mega_dir = target_dir / "mega-flat-dir"
    mega_dir.mkdir(parents=True, exist_ok=True)
    for i in range(profile.flat_files):
        (mega_dir / f"flat-feature-{i:05d}.feature").write_text(
            mega_flat_feature_content(
                i, tag_line(pool, 500000 + i, profile.tags_per_feature)
            ),
            encoding="utf-8",
        )
    for i in range(profile.flat_noise_files):
        (mega_dir / f"asset-{i:05d}.json").write_text(
            '{"mock": true}\n', encoding="utf-8"
        )

    # 3. Deeply branching nested hierarchy with tagged features at every level.
    deep_root = target_dir / "deep"
    deep_root.mkdir(parents=True, exist_ok=True)

    def write_level_files(directory: Path, level: int, offset: int) -> None:
        directory.mkdir(parents=True, exist_ok=True)
        for i in range(profile.deep_files_per_level):
            seed = 900000 + offset * 100 + i
            (directory / f"deep-edge-{level:02d}-{i:02d}.feature").write_text(
                realistic_feature_content(
                    99, i, tag_line(pool, seed, profile.tags_per_feature)
                ),
                encoding="utf-8",
            )
        (directory / "deep-noise.md").write_text(
            f"# deep level {level}\n", encoding="utf-8"
        )

    write_level_files(deep_root, 0, 0)
    path = deep_root
    for lvl in range(1, profile.deep_depth + 1):
        path = path / f"layer-{lvl:02d}-enterprise-domain"
        write_level_files(path, lvl, lvl)
        if lvl in DEEP_BRANCH_LEVELS and lvl < profile.deep_depth:
            branch_depth = min(DEEP_BRANCH_DEPTH, profile.deep_depth - lvl)
            for b in range(profile.deep_branches):
                bpath = path
                for bl in range(branch_depth):
                    bpath = bpath / f"branch-{b}-satellite-level-{bl:02d}"
                    write_level_files(bpath, lvl, 1000 + b * 100 + bl)

    # Very long ASCII+CJK leaf name (135 chars / 247 UTF-8 bytes, under
    # NAME_MAX) to stress truncation & width.
    long_slug = (
        "long-tail-integration-suite-"
        "-cross-region-deep-chain-verification-extended-tail"
        + "跨区域深度链路验证超级长目录" * 4
    )
    assert len(long_slug.encode("utf-8")) <= 255  # NAME_MAX safety
    long_leaf = deep_root / long_slug
    write_level_files(long_leaf, profile.deep_depth + 1, 2000)

    # 4. Mega single-file stress & heavy-steps & edge-case features.
    stress_dir = target_dir / "stress-suites"
    stress_dir.mkdir(parents=True, exist_ok=True)
    (stress_dir / f"large-{profile.large_scenarios}-scenarios.feature").write_text(
        large_feature_content(
            profile.large_scenarios, tag_line(pool, 700000, profile.tags_per_feature)
        ),
        encoding="utf-8",
    )
    (stress_dir / "heavy-tables-and-docstrings.feature").write_text(
        heavy_steps_feature_content(
            profile.heavy_table_rows, tag_line(pool, 710000, profile.tags_per_feature)
        ),
        encoding="utf-8",
    )
    (stress_dir / "unicode-wide-stress.feature").write_text(
        unicode_wide_feature_content(), encoding="utf-8"
    )
    (stress_dir / "multi-rule-examples-stress.feature").write_text(
        multi_rule_examples_feature_content(), encoding="utf-8"
    )
    # Comment-only tolerance fixture: intentionally tag-free (a bare @tag line
    # without a Feature: header is not valid Gherkin).
    (stress_dir / "empty-only-comments.feature").write_text(
        "# 仅包含注释的文件，用于验证空特征容错\n# line 2\n", encoding="utf-8"
    )
    # Malformed tag-only draft: orphan tags, no Feature header.
    (stress_dir / "tag-only-no-feature.feature").write_text(
        "@orphan-tag-only @regression\n", encoding="utf-8"
    )
    (stress_dir / "incomplete-syntax.feature").write_text(
        tag_line(pool, 720000, profile.tags_per_feature)
        + "@broken\nFeature: 未写完的草稿文件\n  Scenario: 缺少步骤\n",
        encoding="utf-8",
    )

    # 5. Symlink alias + optional cyclic symlink (cycle-safety stress).
    try:
        (target_dir / "linked-stress-alias").symlink_to(stress_dir)
    except OSError:
        pass
    if symlink_loop:
        try:
            (deep_root / "loop-back").symlink_to(deep_root)
        except OSError:
            pass

    # 6. Seed rich replay history runs with per-run case entries.
    history_root = target_dir / ".teshi" / "logs" / "replay-screenshots"
    # Reference the first generated feature so recorded cases resolve against
    # real project files when the fixture is opened in the TUI.
    first_feature_rel = (
        module_dirs[0].relative_to(target_dir).as_posix() + "/feature-000.feature"
        if module_dirs
        else "modules/module-000/feature-000.feature"
    )
    scenario_names = [
        f"场景 {rule * 10 + s} — 用户完成 0-0-{rule * 10 + s} 🚀"
        for rule in range(3)
        for s in range(3)
    ]
    for r in range(profile.history_runs):
        run_dir = history_root / f"run-{r:04d}"
        run_dir.mkdir(parents=True, exist_ok=True)
        status = "failed" if r % 5 == 0 else "passed"
        events: list[dict] = [
            {"type": "stderr", "message": f"replay run {r} started"},
        ]
        for c in range(profile.history_cases_per_run):
            case_id = f"c{r:04d}-{c:04d}"
            scenario = scenario_names[c % len(scenario_names)]
            case_failed = status == "failed" and c % 7 == 0
            events.append(
                {
                    "type": "start_case",
                    "case_id": case_id,
                    "feature": first_feature_rel,
                    "name": scenario,
                }
            )
            for step in range(3):
                step_id = f"{case_id}:L{step * 2 + 1}"
                events.append(
                    {
                        "type": "start_step",
                        "case_id": case_id,
                        "step_id": step_id,
                        "text": f"Given 前置条件 {c}-{step} 已就绪",
                    }
                )
                if case_failed and step == 1:
                    events.append(
                        {
                            "type": "end_step",
                            "case_id": case_id,
                            "step_id": step_id,
                            "status": "failed",
                            "message": f"AssertionError: expected 200 but got 502 on run-{r:04d}",
                        }
                    )
                    break
                events.append(
                    {
                        "type": "end_step",
                        "case_id": case_id,
                        "step_id": step_id,
                        "status": "passed",
                    }
                )
            events.append(
                {
                    "type": "case_failed" if case_failed else "case_passed",
                    "case_id": case_id,
                    "duration_ms": 12 + c * 3,
                }
            )
        (run_dir / "run.json").write_text(
            json.dumps(
                {
                    "schema_version": 2,
                    "id": f"run-{r:04d}",
                    "started_at": f"2026-12-0{(r % 9) + 1}T10:00:00Z",
                    "status": status,
                    "events": events,
                },
                ensure_ascii=False,
                separators=(",", ":"),
            ),
            encoding="utf-8",
        )

    # 7. Initialize git repo + commit + heavy dirty working tree.
    dirty_counts = {"modified": 0, "untracked": 0, "deleted": 0, "scenarios_deleted": 0}
    if with_git:
        subprocess.run(["git", "init", "-q"], cwd=target_dir, check=True)
        subprocess.run(
            ["git", "config", "user.name", "Teshi Perf"], cwd=target_dir, check=True
        )
        subprocess.run(
            ["git", "config", "user.email", "perf@example.com"],
            cwd=target_dir,
            check=True,
        )
        subprocess.run(["git", "add", "."], cwd=target_dir, check=True)
        subprocess.run(
            ["git", "commit", "-q", "-m", "seed complex perf fixture"],
            cwd=target_dir,
            check=True,
        )

        # Modified: spread across nested modules and deep spine levels.
        modified_targets: list[Path] = []
        for d in range(min(profile.dirty_modified, max(1, profile.modules))):
            mod_dir = module_dirs[d % len(module_dirs)]
            modified_targets.append(mod_dir / "feature-000.feature")
        deep_level = min(4, profile.deep_depth)
        deep_spine = deep_root
        for lvl in range(1, deep_level + 1):
            deep_spine = deep_spine / f"layer-{lvl:02d}-enterprise-domain"
        deep_mod_limit = (
            max(1, profile.deep_files_per_level // 2)
            if profile.deep_files_per_level > 0
            else 0
        )
        for i in range(min(profile.dirty_modified // 3, deep_mod_limit)):
            modified_targets.append(
                deep_spine / f"deep-edge-{deep_level:02d}-{i:02d}.feature"
            )
        for f_path in modified_targets:
            if not f_path.exists():
                continue
            f_path.write_text(
                f_path.read_text(encoding="utf-8")
                + "\n  @wip @modified\n  Scenario: 新增的未提交变更场景\n    Given 变更前置\n    Then 变更校验\n",
                encoding="utf-8",
            )
            dirty_counts["modified"] += 1

        # Deleted: tracked features removed from both mega-flat-dir and deep spine.
        flat_deleted = [
            p
            for p in (
                mega_dir / f"flat-feature-{i:05d}.feature"
                for i in range(profile.flat_files)
            )
            if p.exists() and p not in modified_targets
        ]
        deep_deleted = [
            p
            for p in (
                deep_spine / f"deep-edge-{deep_level:02d}-{i:02d}.feature"
                for i in range(profile.deep_files_per_level)
            )
            if p.exists() and p not in modified_targets
        ]
        deleted_candidates: list[Path] = []
        for idx in range(max(len(flat_deleted), len(deep_deleted))):
            if idx < len(flat_deleted):
                deleted_candidates.append(flat_deleted[idx])
            if idx < len(deep_deleted):
                deleted_candidates.append(deep_deleted[idx])
        for d_path in deleted_candidates[: profile.dirty_deleted]:
            d_path.unlink()
            dirty_counts["deleted"] += 1

        # Untracked: brand-new tagged features.
        for i in range(profile.dirty_untracked):
            where = mega_dir if i % 2 == 0 else deep_root
            (where / f"untracked-new-{i:05d}.feature").write_text(
                mega_flat_feature_content(
                    90000 + i, tag_line(pool, 950000 + i, profile.tags_per_feature)
                ),
                encoding="utf-8",
            )
            dirty_counts["untracked"] += 1

        # Deleted scenarios: rewrite the mega stress file without its tail.
        large_path = stress_dir / f"large-{profile.large_scenarios}-scenarios.feature"
        dropped = min(100, profile.large_scenarios // 10)
        original = large_path.read_text(encoding="utf-8")
        truncated = truncate_trailing_scenarios(original, dropped)
        truncated += (
            "\n    @wip\n    Scenario: 压力文件末尾新增场景\n      Given 新增步骤\n      Then 完成\n"
        )
        large_path.write_text(truncated, encoding="utf-8")
        dirty_counts["scenarios_deleted"] = dropped

    elapsed = time.perf_counter() - t0
    feature_count = sum(1 for _ in target_dir.rglob("*.feature"))
    print(f"Generated complex teshi perf project at: {target_dir} (in {elapsed:.2f}s)")
    print(f"  - Total .feature files: {feature_count}")
    print(
        f"    * modules/ (nesting depth {profile.module_nesting_depth}): "
        f"{profile.modules * profile.files_per_module} structured .feature files (+ .md noise)"
    )
    print(
        f"    * mega-flat-dir/: {profile.flat_files} flat .feature files + {profile.flat_noise_files} .json noise"
    )
    print(
        f"    * deep/ (depth {profile.deep_depth}, {profile.deep_branches} branches at levels {DEEP_BRANCH_LEVELS}): "
        "tagged features at every level"
    )
    print(
        f"    * stress-suites/: {profile.large_scenarios}-scenario file, {profile.heavy_table_rows}-row table file, "
        "unicode-wide, multi-rule/examples, comment-only & malformed fixtures"
    )
    print(
        f"  - Tag pool: {len(pool)} distinct tags; every valid file carries {profile.tags_per_feature}+ feature tags"
    )
    print(
        f"  - {profile.history_runs} replay runs × {profile.history_cases_per_run} cases under .teshi/logs/replay-screenshots/"
    )
    if with_git:
        print(
            f"  - Git dirty tree: {dirty_counts['modified']} modified, {dirty_counts['untracked']} untracked, "
            f"{dirty_counts['deleted']} deleted features, {dirty_counts['scenarios_deleted']} deleted scenarios in mega file"
        )
    return {"feature_count": feature_count, "elapsed_s": elapsed}


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Generate configurable-scale teshi Explore perf test project."
    )
    parser.add_argument(
        "output",
        nargs="?",
        default="/tmp/teshi-perf-demo",
        help="Output project directory (default: /tmp/teshi-perf-demo)",
    )
    parser.add_argument(
        "--preset",
        choices=sorted(PRESETS.keys()),
        default="medium",
        help="Scale preset: medium (~1.5k files), large (~6k), xlarge (~16k), extreme (~30k+)",
    )
    parser.add_argument(
        "--scale",
        type=float,
        default=1.0,
        help="Multiplier applied on top of preset counts (does NOT scale deep_depth/module_nesting_depth)",
    )
    parser.add_argument("--modules", type=int, help="Override number of module-* directories")
    parser.add_argument("--files-per-module", type=int, help="Override .feature files per module")
    parser.add_argument("--flat-files", type=int, help="Override .feature files in mega-flat-dir/")
    parser.add_argument("--flat-noise-files", type=int, help="Override .json noise files in mega-flat-dir/")
    parser.add_argument("--large-scenarios", type=int, help="Override scenarios in the mega stress file")
    parser.add_argument("--heavy-table-rows", type=int, help="Override rows in DataTable/Examples stress file")
    parser.add_argument("--history-runs", type=int, help="Override number of replay run.json manifests")
    parser.add_argument("--dirty-modified", type=int, help="Override modified .feature count in git working tree")
    parser.add_argument("--module-nesting-depth", type=int, help="Nesting levels above each module-* dir")
    parser.add_argument("--deep-depth", type=int, help="Max depth of the deep/ hierarchy")
    parser.add_argument("--deep-branches", type=int, help="Side branches spawned at deep spine levels")
    parser.add_argument("--deep-files-per-level", type=int, help=".feature files written at every deep/ level")
    parser.add_argument("--tag-pool-size", type=int, help="Distinct global tags across namespaces")
    parser.add_argument("--tags-per-feature", type=int, help="Feature-level tags on every valid .feature file")
    parser.add_argument("--dirty-deleted", type=int, help="Deleted tracked .feature files (git mode)")
    parser.add_argument("--dirty-untracked", type=int, help="Untracked .feature files (git mode)")
    parser.add_argument("--history-cases-per-run", type=int, help="Case entries per replay run.json")
    parser.add_argument("--no-git", action="store_true", help="Skip git init and dirty diff generation")
    parser.add_argument("--no-symlink-loop", action="store_true", help="Skip the cyclic deep/loop-back symlink")
    args = parser.parse_args()

    base = PRESETS[args.preset]
    s = max(0.1, args.scale)

    def scaled(name: str, override: int | None, minimum: int = 0) -> int:
        if override is not None:
            return override
        return max(minimum, int(getattr(base, name) * s))

    profile = ScaleProfile(
        modules=scaled("modules", args.modules, 1),
        files_per_module=scaled("files_per_module", args.files_per_module, 1),
        flat_files=scaled("flat_files", args.flat_files, 0),
        flat_noise_files=scaled("flat_noise_files", args.flat_noise_files, 0),
        large_scenarios=scaled("large_scenarios", args.large_scenarios, 10),
        heavy_table_rows=scaled("heavy_table_rows", args.heavy_table_rows, 5),
        history_runs=scaled("history_runs", args.history_runs, 0),
        dirty_modified=scaled("dirty_modified", args.dirty_modified, 0),
        # Depth fields are NOT scaled: OS PATH_MAX safety.
        module_nesting_depth=(
            args.module_nesting_depth
            if args.module_nesting_depth is not None
            else base.module_nesting_depth
        ),
        deep_depth=args.deep_depth if args.deep_depth is not None else base.deep_depth,
        deep_branches=(
            args.deep_branches if args.deep_branches is not None else base.deep_branches
        ),
        deep_files_per_level=(
            args.deep_files_per_level
            if args.deep_files_per_level is not None
            else base.deep_files_per_level
        ),
        tag_pool_size=(
            args.tag_pool_size if args.tag_pool_size is not None else base.tag_pool_size
        ),
        tags_per_feature=(
            args.tags_per_feature if args.tags_per_feature is not None else base.tags_per_feature
        ),
        dirty_deleted=scaled("dirty_deleted", args.dirty_deleted, 0),
        dirty_untracked=scaled("dirty_untracked", args.dirty_untracked, 0),
        history_cases_per_run=(
            args.history_cases_per_run
            if args.history_cases_per_run is not None
            else base.history_cases_per_run
        ),
    )
    generate_project(
        Path(args.output),
        profile,
        with_git=not args.no_git,
        symlink_loop=not args.no_symlink_loop,
    )


if __name__ == "__main__":
    main()