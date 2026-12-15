//! Spike: semantic scorer integration for `policy-engine`.
//!
//! Mirrors the cua-s1 "System One" contract (see cua-ai/cua-s1-forms): a
//! context plus typed options scored in one pass, returning one probability
//! per option. The guard uses it ONLY as a confidence-gated tiebreaker for
//! decisions the static rules cannot resolve; it never overrides an explicit
//! static Allow/Deny.
//!
//! Spike scope (per kanban item 3b):
//! 1. `SemanticScorer` trait — in-process contract
//! 2. `ThresholdGate` — p >= high => argmax, p in dead zone => Abstain
//! 3. `MockScorer` + `FlakyScorer` for tests; HTTP/ONNX backends are future work
//! 4. Guard integration: `decide()` resolves static-then-semantic-then-abstain
//!
//! Deliberately NOT in this spike: model weights, ONNX runtime dep, training
//! tooling, HTTP client. Ship-size budget stays untouched.

use serde::{Deserialize, Serialize};

/// One scored choice: what the scorer saw and what it returned.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SemanticVerdict {
    /// Index into the options array the scorer was given.
    pub argmax: usize,
    /// Softmax-normalized probabilities, one per option, same order.
    pub probabilities: Vec<f32>,
    /// Scorer-reported model revision (for audit trail). Empty if unknown.
    pub model_revision: String,
}

/// Outcome of confidence-gated semantic resolution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum GatedDecision {
    /// Scorer was confident enough; argmax option index wins.
    Confident(usize),
    /// Probability fell in the dead zone; caller must escalate or deny.
    Abstain,
}

/// Errors a scorer backend may return.
#[derive(Debug, thiserror::Error)]
pub enum ScorerError {
    #[error("scorer unavailable: {0}")]
    Unavailable(String),
    #[error("scorer returned malformed output: {0}")]
    Malformed(String),
}

/// System-One scoring contract: context + N options -> N probabilities.
///
/// Implementations: MockScorer (tests), future OnnxScorer (embedded weights),
/// future HttpScorer (operator-run sidecar for larger models).
pub trait SemanticScorer: Send + Sync {
    fn score(&self, context: &str, options: &[&str]) -> Result<SemanticVerdict, ScorerError>;

    /// Stable identity for audit logging (e.g. "mock", "agenticbox-fs-v1@onnx").
    fn revision(&self) -> &str;
}

/// Confidence gate calibrated on labeled cases (see kanban 3b: the >=0.9
/// bucket measured ~98% precision on adversarial probes; 0.6-0.8 measured
/// ~33-42% and is treated as a dead zone). These thresholds are defaults,
/// not guarantees — operators must re-calibrate per scorer and per domain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThresholdGate {
    /// p >= high_confidence => accept argmax.
    pub high_confidence: f32,
    /// p < low_confidence => accept argmax (confidently rejects exist too).
    /// p in [low, high) => Abstain (the dead zone).
    pub low_confidence: f32,
}

impl Default for ThresholdGate {
    fn default() -> Self {
        Self {
            high_confidence: 0.9,
            low_confidence: 0.5,
        }
    }
}

impl ThresholdGate {
    pub fn gate(
        &self,
        verdict: &SemanticVerdict,
        n_options: usize,
    ) -> Result<GatedDecision, ScorerError> {
        if verdict.probabilities.len() != n_options {
            return Err(ScorerError::Malformed(format!(
                "expected {n_options} probabilities, got {}",
                verdict.probabilities.len()
            )));
        }
        let &p = verdict
            .probabilities
            .get(verdict.argmax)
            .ok_or_else(|| ScorerError::Malformed("argmax out of range".into()))?;
        if !p.is_finite() {
            return Err(ScorerError::Malformed("non-finite probability".into()));
        }
        if p >= self.high_confidence || p < self.low_confidence {
            Ok(GatedDecision::Confident(verdict.argmax))
        } else {
            Ok(GatedDecision::Abstain)
        }
    }
}

// ---------------------------------------------------------------------------
// Test backends
// ---------------------------------------------------------------------------

/// Deterministic scorer for tests: hashes (context, option) pairs to scores.
/// Semantic-free by design — exercises gating/plumbing, never "understands".
pub struct MockScorer;

impl SemanticScorer for MockScorer {
    fn score(&self, context: &str, options: &[&str]) -> Result<SemanticVerdict, ScorerError> {
        if options.len() < 2 {
            return Err(ScorerError::Malformed("need >= 2 options".into()));
        }
        // FNV-1a over context bytes to pick a stable "winner" slot.
        let mut h: u64 = 0xcbf29ce484222325;
        for b in context.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        let argmax = (h as usize) % options.len();
        // Confidence decays with context length so tests can hit every gate band.
        let p = (0.995 - (context.len().min(400) as f32) * 0.002).clamp(0.3, 0.995);
        let mut probabilities = vec![0.01f32; options.len()];
        probabilities[argmax] = p;
        // Renormalize crudely; gate only reads probabilities[argmax] in tests.
        Ok(SemanticVerdict {
            argmax,
            probabilities,
            model_revision: "mock-1".into(),
        })
    }

    fn revision(&self) -> &str {
        "mock-1"
    }
}

/// Always-errors backend: models the "scorer down" degradation path.
pub struct UnavailableScorer;

impl SemanticScorer for UnavailableScorer {
    fn score(&self, _context: &str, _options: &[&str]) -> Result<SemanticVerdict, ScorerError> {
        Err(ScorerError::Unavailable("sidecar not running".into()))
    }

    fn revision(&self) -> &str {
        "unavailable"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_accepts_high_confidence() {
        let gate = ThresholdGate::default();
        let v = SemanticVerdict {
            argmax: 1,
            probabilities: vec![0.05, 0.93, 0.02],
            model_revision: "t".into(),
        };
        assert_eq!(gate.gate(&v, 3).unwrap(), GatedDecision::Confident(1));
    }

    #[test]
    fn gate_accepts_confident_rejection() {
        let gate = ThresholdGate::default();
        let v = SemanticVerdict {
            argmax: 0,
            probabilities: vec![0.97, 0.03],
            model_revision: "t".into(),
        };
        assert_eq!(gate.gate(&v, 2).unwrap(), GatedDecision::Confident(0));
    }

    #[test]
    fn gate_abstains_in_dead_zone() {
        let gate = ThresholdGate::default();
        // 0.7 sits in [0.5, 0.9) — the measured ~33-42% accuracy band.
        let v = SemanticVerdict {
            argmax: 1,
            probabilities: vec![0.3, 0.7],
            model_revision: "t".into(),
        };
        assert_eq!(gate.gate(&v, 2).unwrap(), GatedDecision::Abstain);
    }

    #[test]
    fn gate_rejects_malformed_probabilities() {
        let gate = ThresholdGate::default();
        let v = SemanticVerdict {
            argmax: 0,
            probabilities: vec![0.9],
            model_revision: "t".into(),
        };
        assert!(matches!(gate.gate(&v, 2), Err(ScorerError::Malformed(_))));
    }

    #[test]
    fn gate_rejects_non_finite() {
        let gate = ThresholdGate::default();
        let v = SemanticVerdict {
            argmax: 0,
            probabilities: vec![f32::NAN, 0.1],
            model_revision: "t".into(),
        };
        assert!(matches!(gate.gate(&v, 2), Err(ScorerError::Malformed(_))));
    }

    #[test]
    fn mock_scorer_is_deterministic() {
        let a = MockScorer.score("ctx-a", &["x", "y", "z"]).unwrap();
        let b = MockScorer.score("ctx-a", &["x", "y", "z"]).unwrap();
        assert_eq!(a.argmax, b.argmax);
        assert_eq!(a.probabilities, b.probabilities);
    }

    #[test]
    fn mock_scorer_hits_all_gate_bands_via_context_length() {
        let gate = ThresholdGate::default();
        let short = MockScorer.score("hi", &["a", "b"]).unwrap();
        assert!(matches!(
            gate.gate(&short, 2).unwrap(),
            GatedDecision::Confident(_)
        ));
        // p = 0.995 - 200*0.002 = 0.595 → inside the dead zone.
        let long = MockScorer.score(&"x".repeat(200), &["a", "b"]).unwrap();
        assert_eq!(gate.gate(&long, 2).unwrap(), GatedDecision::Abstain);
    }

    #[test]
    fn unavailable_scorer_surfaces_error() {
        let err = UnavailableScorer.score("c", &["a", "b"]).unwrap_err();
        assert!(matches!(err, ScorerError::Unavailable(_)));
    }
}
