//! Rank Cases matching IBM SPSS Statistics (grouped ranking, tie methods,
//! Ntiles, Savage scores, proportion estimates, and Acklam inverse-normal scores).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stat_core::prelude::{Dataset, MeasureLevel};

use crate::compute::{unique_var_name, upsert_numeric_column};
use crate::error::{TransformError, TransformResult};
use crate::TransformReport;

/// Ranking direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RankDirection {
    /// Rank 1 assigned to the smallest value.
    #[default]
    SmallestToLargest,
    /// Rank 1 assigned to the largest value.
    LargestToSmallest,
}

/// Tie-breaking rule for identical numeric values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TieMethod {
    /// Average rank of tied values (SPSS default).
    #[default]
    Mean,
    /// Lowest rank of tied values.
    Low,
    /// Highest rank of tied values.
    High,
    /// Sequential distinct ranks (`1, 2, 2, 3`).
    Sequential,
}

/// Proportion estimation formula used for `ProportionEstimate` and `NormalScores`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProportionFormula {
    /// `(r - 3/8) / (w + 1/4)` (SPSS default).
    #[default]
    Blom,
    /// `(r - 1/3) / (w + 1/3)`.
    Tukey,
    /// `(r - 1/2) / w`.
    Rankit,
    /// `r / (w + 1)`.
    VanDerWaerden,
}

/// Rank-derived score types matching SPSS *Rank Cases: Types*.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RankScoreType {
    /// Ordinary rank (`R{var}`).
    Rank,
    /// Exponential Savage scores (`S{var}`).
    Savage,
    /// Fractional rank `r / n` (`P{var}` / `F{var}`).
    FractionalRank,
    /// Fractional rank as percentage `100 * r / n`.
    FractionalRankPercent,
    /// Sum of case weights / group valid count `n`.
    SumOfCaseWeights,
    /// Partition into `groups` equal-sized quantiles (e.g. `4` quartiles, `10` deciles).
    Ntiles { groups: usize },
    /// Proportion estimate via [`ProportionFormula`].
    ProportionEstimate { formula: ProportionFormula },
    /// Normal score `Phi^-1(p)` via [`ProportionFormula`].
    NormalScores { formula: ProportionFormula },
}

/// Configuration for [`rank_cases`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankCasesConfig {
    /// Numeric variables to rank.
    pub variables: Vec<String>,
    /// Optional grouping variables (`BY`).
    pub by_variables: Vec<String>,
    /// Ranking direction.
    pub direction: RankDirection,
    /// Handling of tied values.
    pub ties: TieMethod,
    /// One or more score types to compute per variable.
    pub score_types: Vec<RankScoreType>,
}

/// Peter John Acklam's rational approximation to the inverse standard normal CDF
/// (`Phi^-1(p)`), accurate to `< 1.15e-9` across `(0, 1)`.
pub fn norm_inv(p: f64) -> Option<f64> {
    if !(p > 0.0 && p < 1.0) || !p.is_finite() {
        return None;
    }
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239e0,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838e0,
        -2.549_732_539_343_734e0,
        4.374_664_141_464_968e0,
        2.938_163_982_698_783e0,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996e0,
        3.754_408_661_907_416e0,
    ];
    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    let x = if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    x.is_finite().then_some(x)
}

fn proportion_value(r: f64, w: f64, formula: ProportionFormula) -> Option<f64> {
    let p = match formula {
        ProportionFormula::Blom => (r - 0.375) / (w + 0.25),
        ProportionFormula::Tukey => (r - 1.0 / 3.0) / (w + 1.0 / 3.0),
        ProportionFormula::Rankit => (r - 0.5) / w,
        ProportionFormula::VanDerWaerden => r / (w + 1.0),
    };
    (p.is_finite() && p > 0.0 && p < 1.0).then_some(p)
}

fn build_group_keys(dataset: &Dataset, by_vars: &[String]) -> TransformResult<Vec<String>> {
    let n = dataset.row_count();
    if by_vars.is_empty() {
        return Ok(vec![String::new(); n]);
    }
    let mut col_strings: Vec<Vec<String>> = Vec::with_capacity(by_vars.len());
    for v in by_vars {
        let meta = dataset
            .get_variable(v)
            .cloned()
            .ok_or_else(|| stat_core::error::StatError::VariableNotFound(v.clone()))?;
        let col: Vec<String> = if meta.var_type.is_string() {
            dataset
                .extract_valid_str(v, true, false)?
                .into_iter()
                .map(|o| o.unwrap_or_else(|| "\0MISSING".into()))
                .collect()
        } else {
            dataset
                .extract_valid_f64(v, true, false)?
                .into_iter()
                .map(|o| o.map_or_else(|| "\0MISSING".into(), |x| format!("{x:.12}")))
                .collect()
        };
        col_strings.push(col);
    }

    let mut keys = Vec::with_capacity(n);
    for row in 0..n {
        let mut key = String::new();
        for (c_idx, col) in col_strings.iter().enumerate() {
            if c_idx > 0 {
                key.push('\u{001F}');
            }
            key.push_str(&col[row]);
        }
        keys.push(key);
    }
    Ok(keys)
}

fn score_prefix_and_label(score: RankScoreType, var: &str) -> (String, String, u8) {
    match score {
        RankScoreType::Rank => (format!("R{var}"), format!("Rank of {var}"), 3),
        RankScoreType::Savage => (format!("S{var}"), format!("Savage Score of {var}"), 4),
        RankScoreType::FractionalRank => {
            (format!("F{var}"), format!("Fractional Rank of {var}"), 4)
        }
        RankScoreType::FractionalRankPercent => (
            format!("P{var}"),
            format!("Fractional Rank Percent of {var}"),
            2,
        ),
        RankScoreType::SumOfCaseWeights => (
            format!("W{var}"),
            format!("Sum of Case Weights of {var}"),
            0,
        ),
        RankScoreType::Ntiles { groups } => {
            (format!("N{var}"), format!("Ntiles({groups}) of {var}"), 0)
        }
        RankScoreType::ProportionEstimate { .. } => (
            format!("PR{var}"),
            format!("Proportion Estimate of {var}"),
            4,
        ),
        RankScoreType::NormalScores { .. } => {
            (format!("NS{var}"), format!("Normal Score of {var}"), 4)
        }
    }
}

/// Computes SPSS-compatible ranks and rank-derived scores, optionally grouped by `by_variables`.
pub fn rank_cases(
    dataset: &mut Dataset,
    cfg: &RankCasesConfig,
) -> TransformResult<TransformReport> {
    if cfg.variables.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one numeric variable for Rank Cases".into(),
        ));
    }
    if cfg.score_types.is_empty() {
        return Err(TransformError::InvalidConfig(
            "select at least one rank score type".into(),
        ));
    }
    for st in &cfg.score_types {
        if let RankScoreType::Ntiles { groups } = st {
            if *groups < 2 {
                return Err(TransformError::InvalidConfig(
                    "Ntiles groups must be at least 2".into(),
                ));
            }
        }
    }

    let n = dataset.row_count();
    let group_keys = build_group_keys(dataset, &cfg.by_variables)?;
    let mut created = Vec::new();

    for var_name in &cfg.variables {
        let vals = dataset.extract_valid_f64(var_name, false, false)?;

        // Group valid rows by group key.
        let mut groups: BTreeMap<&str, Vec<(usize, f64)>> = BTreeMap::new();
        for (row_idx, opt) in vals.iter().enumerate() {
            if let Some(v) = *opt {
                groups
                    .entry(group_keys[row_idx].as_str())
                    .or_default()
                    .push((row_idx, v));
            }
        }

        // Pre-allocate outputs per requested score type.
        let mut outputs: Vec<Vec<Option<f64>>> = vec![vec![None; n]; cfg.score_types.len()];

        for entries in groups.values_mut() {
            match cfg.direction {
                RankDirection::SmallestToLargest => {
                    entries.sort_by(|a, b| a.1.total_cmp(&b.1));
                }
                RankDirection::LargestToSmallest => {
                    entries.sort_by(|a, b| b.1.total_cmp(&a.1));
                }
            }
            let m = entries.len();
            if m == 0 {
                continue;
            }
            let m_f = m as f64;

            // Precompute harmonic tail sum for Savage scores:
            // savage(pos_1based) = sum_{j=1..=pos} 1 / (m - j + 1) - 1
            let mut savage_at = vec![0.0_f64; m];
            let mut running = 0.0_f64;
            for (j, slot) in savage_at.iter_mut().enumerate().take(m) {
                running += 1.0 / (m - j) as f64;
                *slot = running - 1.0;
            }

            // Walk tie runs.
            let mut i = 0usize;
            let mut seq_rank = 0usize;
            while i < m {
                let mut end = i + 1;
                while end < m && (entries[end].1 - entries[i].1).abs() == 0.0 {
                    end += 1;
                }
                seq_rank += 1;
                let low_r = (i + 1) as f64;
                let high_r = end as f64;
                let mean_r = 0.5 * (low_r + high_r);

                let assigned_rank = match cfg.ties {
                    TieMethod::Mean => mean_r,
                    TieMethod::Low => low_r,
                    TieMethod::High => high_r,
                    TieMethod::Sequential => seq_rank as f64,
                };

                // Average Savage score across tied positions (SPSS convention).
                let avg_savage = savage_at[i..end].iter().sum::<f64>() / (end - i) as f64;

                for &(row_idx, _) in &entries[i..end] {
                    for (s_idx, &score_type) in cfg.score_types.iter().enumerate() {
                        let val = match score_type {
                            RankScoreType::Rank => Some(assigned_rank),
                            RankScoreType::Savage => Some(avg_savage),
                            RankScoreType::FractionalRank => Some(assigned_rank / m_f),
                            RankScoreType::FractionalRankPercent => {
                                Some(100.0 * assigned_rank / m_f)
                            }
                            RankScoreType::SumOfCaseWeights => Some(m_f),
                            RankScoreType::Ntiles { groups: g } => {
                                let tile =
                                    ((assigned_rank * g as f64) / (m_f + 1.0)).floor() as usize + 1;
                                Some(tile.clamp(1, g) as f64)
                            }
                            RankScoreType::ProportionEstimate { formula } => {
                                proportion_value(assigned_rank, m_f, formula)
                            }
                            RankScoreType::NormalScores { formula } => {
                                proportion_value(assigned_rank, m_f, formula).and_then(norm_inv)
                            }
                        };
                        outputs[s_idx][row_idx] = val;
                    }
                }

                i = end;
            }
        }

        for (s_idx, &score_type) in cfg.score_types.iter().enumerate() {
            let (raw_name, label, decimals) = score_prefix_and_label(score_type, var_name);
            let col_name = unique_var_name(dataset, &raw_name);
            let measure = match score_type {
                RankScoreType::Ntiles { .. } => MeasureLevel::Ordinal,
                _ => MeasureLevel::Scale,
            };
            upsert_numeric_column(
                dataset,
                &col_name,
                std::mem::take(&mut outputs[s_idx]),
                Some(label),
                Some(measure),
                Some(decimals),
            )?;
            created.push(col_name);
        }
    }

    dataset.validate_integrity()?;
    Ok(TransformReport {
        operation: "Rank Cases".into(),
        summary: format!(
            "Created {} rank variable(s) for {} source variable(s)",
            created.len(),
            cfg.variables.len()
        ),
        created_variables: created,
        modified_variables: Vec::new(),
        cases_affected: n,
        warnings: Vec::new(),
        details: None,
    })
}
