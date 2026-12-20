//! 通过率只升不降守卫。
//!
//! `conformance/ratchet.json` 记录每个「文字/特性」格子当前的通过数。CI 用本次结果比对：
//! 任何格子的通过数下降、或格子消失，都判红。通过数上升后用 `ratchet bump` 把基线抬上去，
//! 和改动同一个 PR 提交。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub pass: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Ratchet {
    /// 键为 `<文字>/<特性>`，如 `japanese/vertical-ruby`。
    pub cells: BTreeMap<String, Cell>,
}

impl Ratchet {
    pub fn from_json(text: &str) -> Result<Ratchet, String> {
        serde_json::from_str(text).map_err(|e| format!("ratchet JSON 无法解析：{e}"))
    }

    pub fn to_json(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("Ratchet 序列化不会失败");
        s.push('\n');
        s
    }
}

/// 返回所有退步与非法格子；空表示守卫通过。
pub fn check(baseline: &Ratchet, results: &Ratchet) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    for (key, base) in &baseline.cells {
        if base.pass > base.total {
            errors.push(format!(
                "{key}：基线非法，通过数 {} 大于总数 {}",
                base.pass, base.total
            ));
        }
        match results.cells.get(key) {
            None => errors.push(format!(
                "{key}：本次结果里没有这个格子（基线 {}/{}）",
                base.pass, base.total
            )),
            Some(now) => {
                if now.pass < base.pass {
                    errors.push(format!(
                        "{key}：通过数从 {}/{} 降到 {}/{}",
                        base.pass, base.total, now.pass, now.total
                    ));
                }
                if now.pass > now.total {
                    errors.push(format!("{key}：通过数 {} 大于总数 {}", now.pass, now.total));
                }
            }
        }
    }
    for (key, now) in &results.cells {
        if !baseline.cells.contains_key(key) && now.pass > now.total {
            errors.push(format!(
                "{key}：新增格子通过数 {} 大于总数 {}",
                now.pass, now.total
            ));
        }
    }
    errors
}

/// 子集模式（供 G6 分层 PR 使用）：仅校验本次实测覆盖的格子，同时强制 `required_cells` 全部完整覆盖。
///
/// 与全量 [`check`] 同口径：
/// - `required_cells` 中的每个格子必须出现且总数不低于基线（防止分层计算漏跑或截断受影响格子），
///   且通过数不得低于基线（保留 Q2 逐格只升不降守卫）；
/// - 未指定 `required_cells` 时，对 `results` 中出现的全部格子执行同口径的完整总数与不退步校验；
/// - 因多特性用例附带命中的非必测格子（`now.total < base.total`），其子集失败数不得超过基线允许的失败数
///   （基线 100% 时即要求零失败）。
pub fn check_subset(
    baseline: &Ratchet,
    results: &Ratchet,
    required_cells: &BTreeSet<String>,
) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    if results.cells.is_empty() {
        errors.push("子集 ratchet 结果为空，至少需要覆盖 1 个格子".to_owned());
        return errors;
    }
    for req in required_cells {
        if !results.cells.contains_key(req) {
            errors.push(format!("{req}：本次受影响/必测格子缺失，拒绝放行"));
        }
    }
    for (key, now) in &results.cells {
        if now.pass > now.total {
            errors.push(format!("{key}：通过数 {} 大于总数 {}", now.pass, now.total));
            continue;
        }
        let Some(base) = baseline.cells.get(key) else {
            continue;
        };
        if base.pass > base.total {
            errors.push(format!(
                "{key}：基线非法，通过数 {} 大于总数 {}",
                base.pass, base.total
            ));
            continue;
        }
        let enforce_full_cell = required_cells.is_empty() || required_cells.contains(key);
        if enforce_full_cell {
            if now.total < base.total {
                errors.push(format!(
                    "{key}：覆盖总数从 {} 缩减到 {}（分层未闭合该格子的全部语料）",
                    base.total, now.total
                ));
            }
            if now.pass < base.pass {
                errors.push(format!(
                    "{key}：通过数从 {}/{} 降到 {}/{}",
                    base.pass, base.total, now.pass, now.total
                ));
            }
        } else if now.total >= base.total {
            if now.pass < base.pass {
                errors.push(format!(
                    "{key}：通过数从 {}/{} 降到 {}/{}",
                    base.pass, base.total, now.pass, now.total
                ));
            }
        } else {
            let base_allowed_failures = base.total - base.pass;
            let subset_failures = now.total - now.pass;
            if subset_failures > base_allowed_failures {
                errors.push(format!(
                    "{key}：附带命中的子集出现 {subset_failures} 处失败（{}/{}），超过基线允许值 {base_allowed_failures}（基线 {}/{}）",
                    now.pass, now.total, base.pass, base.total
                ));
            }
        }
    }
    errors
}

/// 把基线抬到本次结果（只升不降；新格子直接收进来）。
pub fn bump(baseline: &Ratchet, results: &Ratchet) -> Ratchet {
    let mut next = baseline.clone();
    for (key, now) in &results.cells {
        let entry = next.cells.entry(key.clone()).or_insert(*now);
        if now.pass >= entry.pass {
            *entry = *now;
        }
    }
    next
}
