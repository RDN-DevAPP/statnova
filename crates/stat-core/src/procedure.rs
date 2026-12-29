//! Procedure plugin contract, parameter bag, execution context and registry.
//!
//! Every statistical procedure in `stat-base`, `stat-glm`, `stat-ml` and
//! `stat-addons` implements [`StatisticalProcedure`] and is registered in a
//! [`ProcedureRegistry`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::dataset::Dataset;
use crate::error::{StatError, StatResult};
use crate::output::ProcedureOutput;

/// Top-level category mirroring the IBM SPSS *Analyze* menu structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcedureCategory {
    /// Descriptive Statistics (Frequencies, Descriptives, Explore, Crosstabs, ...).
    DescriptiveStatistics,
    /// Bayesian Statistics.
    BayesianStatistics,
    /// Compare Means and Proportions (t-tests, One-Way ANOVA, ...).
    CompareMeans,
    /// General Linear Model (Univariate, Multivariate, Repeated Measures).
    GeneralLinearModel,
    /// Generalized Linear Models & GEE.
    GeneralizedLinearModels,
    /// Mixed Models.
    MixedModels,
    /// Correlate (Bivariate, Partial, Distances, Canonical).
    Correlate,
    /// Regression (Linear, Logistic, Ordinal, Nonlinear, ...).
    Regression,
    /// Loglinear.
    Loglinear,
    /// Neural Networks (MLP, RBF).
    NeuralNetworks,
    /// Classify (Cluster, Discriminant, Trees, Nearest Neighbor, ROC).
    Classify,
    /// Dimension Reduction (Factor, Correspondence, Optimal Scaling).
    DimensionReduction,
    /// Scale (Reliability, Multidimensional Scaling).
    Scale,
    /// Nonparametric Tests.
    NonparametricTests,
    /// Forecasting / Time Series.
    Forecasting,
    /// Survival Analysis.
    Survival,
    /// Multiple Response.
    MultipleResponse,
    /// Missing Value Analysis.
    MissingValueAnalysis,
    /// Multiple Imputation.
    MultipleImputation,
    /// Complex Samples.
    ComplexSamples,
    /// Simulation.
    Simulation,
    /// Quality Control (Control Charts, Pareto).
    QualityControl,
    /// Meta-Analysis.
    MetaAnalysis,
    /// Direct Marketing.
    DirectMarketing,
    /// Custom / user-defined procedure.
    Custom,
}

/// Typed parameter value passed to a [`StatisticalProcedure`].
///
/// Uses an adjacently tagged representation (`{"type": ..., "value": ...}`) so
/// `Int` and `Float` never collide during JSON round-trips.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ParamValue {
    /// Boolean flag.
    Bool(bool),
    /// 64-bit signed integer.
    Int(i64),
    /// 64-bit floating-point number.
    Float(f64),
    /// String value.
    String(String),
    /// List of strings (e.g. variable names).
    StringList(Vec<String>),
    /// Nested parameter map.
    Map(IndexMap<String, ParamValue>),
    /// Explicit null / unset value.
    Null,
}

impl ParamValue {
    /// Short human-readable type name for error messages.
    pub fn kind_name(&self) -> &'static str {
        match self {
            ParamValue::Bool(_) => "bool",
            ParamValue::Int(_) => "int",
            ParamValue::Float(_) => "float",
            ParamValue::String(_) => "string",
            ParamValue::StringList(_) => "string_list",
            ParamValue::Map(_) => "map",
            ParamValue::Null => "null",
        }
    }
}

/// Named parameter bag passed to a [`StatisticalProcedure`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProcedureParams {
    params: IndexMap<String, ParamValue>,
}

impl ProcedureParams {
    /// Creates an empty parameter bag.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder-style insertion.
    pub fn with_param(mut self, key: impl Into<String>, value: ParamValue) -> Self {
        self.params.insert(key.into(), value);
        self
    }

    /// Inserts or replaces a parameter, returning the previous value if any.
    pub fn insert(&mut self, key: impl Into<String>, value: ParamValue) -> Option<ParamValue> {
        self.params.insert(key.into(), value)
    }

    /// Returns the raw parameter value, if present.
    pub fn get(&self, key: &str) -> Option<&ParamValue> {
        self.params.get(key)
    }

    /// Underlying map.
    pub fn as_map(&self) -> &IndexMap<String, ParamValue> {
        &self.params
    }

    /// Optional boolean getter.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        match self.params.get(key) {
            Some(ParamValue::Bool(v)) => Some(*v),
            _ => None,
        }
    }

    /// Optional integer getter.
    pub fn get_i64(&self, key: &str) -> Option<i64> {
        match self.params.get(key) {
            Some(ParamValue::Int(v)) => Some(*v),
            _ => None,
        }
    }

    /// Optional float getter (safely promotes [`ParamValue::Int`] to `f64`).
    pub fn get_f64(&self, key: &str) -> Option<f64> {
        match self.params.get(key) {
            Some(ParamValue::Float(v)) => Some(*v),
            Some(ParamValue::Int(v)) => Some(*v as f64),
            _ => None,
        }
    }

    /// Optional string getter.
    pub fn get_string(&self, key: &str) -> Option<&str> {
        match self.params.get(key) {
            Some(ParamValue::String(s)) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Optional string-list getter.
    pub fn get_string_list(&self, key: &str) -> Option<&[String]> {
        match self.params.get(key) {
            Some(ParamValue::StringList(list)) => Some(list.as_slice()),
            _ => None,
        }
    }

    /// Optional nested map getter.
    pub fn get_map(&self, key: &str) -> Option<&IndexMap<String, ParamValue>> {
        match self.params.get(key) {
            Some(ParamValue::Map(m)) => Some(m),
            _ => None,
        }
    }

    fn missing_or_wrong(&self, key: &str, expected: &str) -> StatError {
        let reason = match self.params.get(key) {
            None => format!("missing required {expected} parameter"),
            Some(v) => format!("expected {expected}, found {}", v.kind_name()),
        };
        StatError::InvalidParameter {
            name: key.to_string(),
            reason,
        }
    }

    /// Required boolean parameter.
    pub fn require_bool(&self, key: &str) -> StatResult<bool> {
        self.get_bool(key)
            .ok_or_else(|| self.missing_or_wrong(key, "bool"))
    }

    /// Required integer parameter.
    pub fn require_i64(&self, key: &str) -> StatResult<i64> {
        self.get_i64(key)
            .ok_or_else(|| self.missing_or_wrong(key, "int"))
    }

    /// Required float parameter (accepts `Int` as well).
    pub fn require_f64(&self, key: &str) -> StatResult<f64> {
        self.get_f64(key)
            .ok_or_else(|| self.missing_or_wrong(key, "float"))
    }

    /// Required string parameter.
    pub fn require_string(&self, key: &str) -> StatResult<&str> {
        self.get_string(key)
            .ok_or_else(|| self.missing_or_wrong(key, "string"))
    }

    /// Required string-list parameter. When `non_empty` is `true`, an empty
    /// list is rejected with [`StatError::InvalidParameter`].
    pub fn require_string_list(&self, key: &str, non_empty: bool) -> StatResult<&[String]> {
        let list = self
            .get_string_list(key)
            .ok_or_else(|| self.missing_or_wrong(key, "string_list"))?;
        if non_empty && list.is_empty() {
            return Err(StatError::InvalidParameter {
                name: key.to_string(),
                reason: "parameter must not be empty".into(),
            });
        }
        Ok(list)
    }
}

/// How user-missing and system-missing values are treated during analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MissingValueHandling {
    /// Exclude any case that has a missing value on any analysis variable.
    #[default]
    Listwise,
    /// Exclude cases only from calculations involving the variable with the missing value.
    Pairwise,
    /// Treat user-missing values as valid values (system-missing still excluded).
    IncludeUserMissing,
}

/// Thread-safe progress callback `(ratio_0_to_1, message)`.
pub type ProgressCallback = Arc<dyn Fn(f32, &str) + Send + Sync>;

/// Runtime context passed to [`StatisticalProcedure::execute`].
#[derive(Clone)]
pub struct ExecutionContext {
    /// Missing-value strategy.
    pub missing_handling: MissingValueHandling,
    /// Confidence level in `(0, 1)`, default `0.95`.
    pub confidence_level: f64,
    /// Optional PRNG seed for reproducible resampling / Monte Carlo procedures.
    pub random_seed: Option<u64>,
    /// Cooperative cancellation flag.
    pub cancel_flag: Arc<AtomicBool>,
    /// Optional progress reporter.
    pub progress: Option<ProgressCallback>,
}

impl Default for ExecutionContext {
    fn default() -> Self {
        ExecutionContext {
            missing_handling: MissingValueHandling::Listwise,
            confidence_level: 0.95,
            random_seed: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            progress: None,
        }
    }
}

impl std::fmt::Debug for ExecutionContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExecutionContext")
            .field("missing_handling", &self.missing_handling)
            .field("confidence_level", &self.confidence_level)
            .field("random_seed", &self.random_seed)
            .field("cancelled", &self.is_cancelled())
            .field("has_progress", &self.progress.is_some())
            .finish()
    }
}

impl ExecutionContext {
    /// `true` if cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancel_flag.load(Ordering::Relaxed)
    }

    /// Requests cooperative cancellation.
    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
    }

    /// Reports progress (clamped to `0.0..=1.0`) if a callback is attached.
    pub fn report_progress(&self, ratio: f32, message: &str) {
        if let Some(cb) = &self.progress {
            cb(ratio.clamp(0.0, 1.0), message);
        }
    }
}

/// Static descriptor of a registered statistical procedure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcedureMetadata {
    /// Canonical identifier, e.g. `"base.descriptives"`.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Menu category.
    pub category: ProcedureCategory,
    /// Short summary of what the procedure computes.
    pub description: String,
    /// Semantic version of the procedure implementation.
    pub version: String,
    /// Whether `SPLIT FILE` is honoured.
    pub supports_split_file: bool,
    /// Whether `WEIGHT BY` is honoured.
    pub supports_weights: bool,
}

/// Contract implemented by every statistical procedure plugin.
pub trait StatisticalProcedure: Send + Sync {
    /// Static metadata describing this procedure.
    fn metadata(&self) -> ProcedureMetadata;

    /// Validates parameters and dataset preconditions before execution.
    fn validate(&self, dataset: &Dataset, params: &ProcedureParams) -> StatResult<()>;

    /// Executes the procedure and produces a [`ProcedureOutput`].
    fn execute(
        &self,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput>;
}

/// Central registry of statistical procedures.
#[derive(Default)]
pub struct ProcedureRegistry {
    procedures: IndexMap<String, Arc<dyn StatisticalProcedure>>,
}

impl std::fmt::Debug for ProcedureRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<&str> = self.procedures.keys().map(String::as_str).collect();
        f.debug_struct("ProcedureRegistry")
            .field("procedures", &ids)
            .finish()
    }
}

impl ProcedureRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of registered procedures.
    pub fn len(&self) -> usize {
        self.procedures.len()
    }

    /// `true` if no procedures are registered.
    pub fn is_empty(&self) -> bool {
        self.procedures.is_empty()
    }

    /// Registers a procedure, rejecting duplicate ids.
    pub fn register(&mut self, proc: Arc<dyn StatisticalProcedure>) -> StatResult<()> {
        let id = proc.metadata().id;
        if self.procedures.contains_key(&id) {
            return Err(StatError::DuplicateProcedureId(id));
        }
        self.procedures.insert(id, proc);
        Ok(())
    }

    /// Looks up a procedure by id.
    pub fn get(&self, procedure_id: &str) -> Option<Arc<dyn StatisticalProcedure>> {
        self.procedures.get(procedure_id).cloned()
    }

    /// Metadata of all registered procedures in registration order.
    pub fn list_metadata(&self) -> Vec<ProcedureMetadata> {
        self.procedures.values().map(|p| p.metadata()).collect()
    }

    /// Metadata of registered procedures belonging to `category`.
    pub fn list_by_category(&self, category: ProcedureCategory) -> Vec<ProcedureMetadata> {
        self.procedures
            .values()
            .map(|p| p.metadata())
            .filter(|m| m.category == category)
            .collect()
    }

    /// Validates, times and executes a procedure by id.
    pub fn run(
        &self,
        procedure_id: &str,
        dataset: &mut Dataset,
        params: &ProcedureParams,
        ctx: &ExecutionContext,
    ) -> StatResult<ProcedureOutput> {
        if ctx.is_cancelled() {
            return Err(StatError::Cancelled);
        }
        let proc = self
            .get(procedure_id)
            .ok_or_else(|| StatError::ProcedureNotFound(procedure_id.to_string()))?;
        dataset.validate_integrity()?;
        proc.validate(dataset, params)?;

        let started = Instant::now();
        let mut output = proc.execute(dataset, params, ctx)?;
        let elapsed = started.elapsed();

        if ctx.is_cancelled() {
            return Err(StatError::Cancelled);
        }
        output.execution_time_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_getters_and_requirements() {
        let mut sub = IndexMap::new();
        sub.insert("k".into(), ParamValue::Int(2));
        let p = ProcedureParams::new()
            .with_param("flag", ParamValue::Bool(true))
            .with_param("count", ParamValue::Int(5))
            .with_param("alpha", ParamValue::Float(0.05))
            .with_param("method", ParamValue::String("pearson".into()))
            .with_param("vars", ParamValue::StringList(vec!["x".into(), "y".into()]))
            .with_param("empty", ParamValue::StringList(vec![]))
            .with_param("opts", ParamValue::Map(sub));

        assert!(p.require_bool("flag").unwrap());
        assert_eq!(p.require_i64("count").unwrap(), 5);
        assert_eq!(p.require_f64("count").unwrap(), 5.0);
        assert_eq!(p.require_f64("alpha").unwrap(), 0.05);
        assert_eq!(p.require_string("method").unwrap(), "pearson");
        assert_eq!(
            p.require_string_list("vars", true).unwrap(),
            &["x".to_string(), "y".to_string()]
        );
        assert!(p.require_string_list("empty", false).unwrap().is_empty());
        assert!(matches!(
            p.require_string_list("empty", true),
            Err(StatError::InvalidParameter { .. })
        ));
        assert!(matches!(
            p.require_string("count"),
            Err(StatError::InvalidParameter { .. })
        ));
        assert!(matches!(
            p.require_string("missing"),
            Err(StatError::InvalidParameter { .. })
        ));
        assert_eq!(p.get_map("opts").unwrap().len(), 1);
    }

    #[test]
    fn param_value_json_roundtrip_distinguishes_int_and_float() {
        let p = ProcedureParams::new()
            .with_param("i", ParamValue::Int(3))
            .with_param("f", ParamValue::Float(3.0))
            .with_param("n", ParamValue::Null);
        let json = serde_json::to_string(&p).unwrap();
        let back: ProcedureParams = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
        assert_eq!(back.get("i"), Some(&ParamValue::Int(3)));
        assert_eq!(back.get("f"), Some(&ParamValue::Float(3.0)));
    }
}
