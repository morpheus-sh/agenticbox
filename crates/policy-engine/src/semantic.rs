use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SemanticVerdict {
    pub argmax: usize,

    pub probabilities: Vec<f32>,

    pub model_revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum GatedDecision {
    Confident(usize),

    Abstain,
}

#[derive(Debug, thiserror::Error)]
pub enum ScorerError {
    #[error("scorer unavailable: {0}")]
    Unavailable(String),
    #[error("scorer returned malformed output: {0}")]
    Malformed(String),
}

pub trait SemanticScorer: Send + Sync {
    fn score(&self, context: &str, options: &[&str]) -> Result<SemanticVerdict, ScorerError>;

    fn revision(&self) -> &str;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThresholdGate {
    pub high_confidence: f32,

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

pub struct MockScorer;

impl SemanticScorer for MockScorer {
    fn score(&self, context: &str, options: &[&str]) -> Result<SemanticVerdict, ScorerError> {
        if options.len() < 2 {
            return Err(ScorerError::Malformed("need >= 2 options".into()));
        }

        let mut h: u64 = 0xcbf29ce484222325;
        for b in context.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        let argmax = (h as usize) % options.len();

        let p = (0.995 - (context.len().min(400) as f32) * 0.002).clamp(0.3, 0.995);
        let mut probabilities = vec![0.01f32; options.len()];
        probabilities[argmax] = p;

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

        let long = MockScorer.score(&"x".repeat(200), &["a", "b"]).unwrap();
        assert_eq!(gate.gate(&long, 2).unwrap(), GatedDecision::Abstain);
    }

    #[test]
    fn unavailable_scorer_surfaces_error() {
        let err = UnavailableScorer.score("c", &["a", "b"]).unwrap_err();
        assert!(matches!(err, ScorerError::Unavailable(_)));
    }
}
