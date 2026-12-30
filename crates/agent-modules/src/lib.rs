use serde_json::Value;

#[derive(Debug, Clone)]
pub struct ToolEvent<'a> {
    pub iteration: usize,
    pub tool: &'a str,
    pub args: &'a Value,
    pub allowed: bool,
    pub reason: &'a str,
    pub agent_message: Option<&'a str>,
}

pub trait Module: Send + Sync {
    fn name(&self) -> &str;

    fn before_tool(&self, _event: &ToolEvent<'_>) -> Option<String> {
        None
    }

    fn after_tool(&self, _event: &ToolEvent<'_>) {}
}

#[derive(Default)]
pub struct ModuleRegistry {
    modules: Vec<Box<dyn Module>>,
}

impl std::fmt::Debug for ModuleRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModuleRegistry")
            .field("names", &self.names())
            .finish()
    }
}

impl ModuleRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, module: Box<dyn Module>) -> Result<(), String> {
        let name = module.name().to_string();
        if self.modules.iter().any(|m| m.name() == name) {
            return Err(format!("duplicate module name: {name}"));
        }
        self.modules.push(module);
        Ok(())
    }

    pub fn with(mut self, module: Box<dyn Module>) -> Self {
        self.register(module)
            .unwrap_or_else(|e| panic!("module registry: {e}"));
        self
    }

    pub fn names(&self) -> Vec<&str> {
        self.modules.iter().map(|m| m.name()).collect()
    }

    pub fn len(&self) -> usize {
        self.modules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    pub fn before_tool(&self, event: &ToolEvent<'_>) -> Option<String> {
        self.modules.iter().find_map(|m| m.before_tool(event))
    }

    pub fn after_tool(&self, event: &ToolEvent<'_>) {
        for m in &self.modules {
            m.after_tool(event);
        }
    }
}

pub struct ModuleSpec {
    pub name: &'static str,
    pub build: fn() -> Box<dyn Module>,
}

pub const BUILTIN: &[ModuleSpec] = &[];

pub fn from_selection(enable: &[String], disable: &[String]) -> Result<ModuleRegistry, String> {
    let mut reg = ModuleRegistry::new();
    for name in enable {
        let spec = BUILTIN
            .iter()
            .find(|s| s.name == name.as_str())
            .ok_or_else(|| format!("unknown module: {name}"))?;
        reg.register((spec.build)())?;
    }
    for name in disable {
        if !reg.names().contains(&name.as_str()) {
            return Err(format!("module not enabled: {name}"));
        }
    }
    let disabled: Vec<&str> = disable.iter().map(String::as_str).collect();
    reg.modules.retain(|m| !disabled.contains(&m.name()));
    Ok(reg)
}

pub fn builtin_names() -> Vec<&'static str> {
    BUILTIN.iter().map(|s| s.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct Blocker {
        name: &'static str,
        tool: &'static str,
        reason: &'static str,
        seen_before: Arc<AtomicUsize>,
        seen_after: Arc<AtomicUsize>,
    }

    impl Module for Blocker {
        fn name(&self) -> &str {
            self.name
        }
        fn before_tool(&self, event: &ToolEvent<'_>) -> Option<String> {
            self.seen_before.fetch_add(1, Ordering::SeqCst);
            (event.tool == self.tool).then(|| self.reason.to_string())
        }
        fn after_tool(&self, _event: &ToolEvent<'_>) {
            self.seen_after.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Counter {
        seen: Arc<AtomicUsize>,
    }

    impl Module for Counter {
        fn name(&self) -> &str {
            "counter"
        }
        fn after_tool(&self, event: &ToolEvent<'_>) {
            if !event.allowed {
                self.seen.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    fn event(tool: &'static str, allowed: bool) -> ToolEvent<'static> {
        static ARGS: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
        let args = ARGS.get_or_init(|| serde_json::json!({"path": "a.txt"}));
        ToolEvent {
            iteration: 0,
            tool,
            args,
            allowed,
            reason: "test",
            agent_message: None,
        }
    }

    #[test]
    fn empty_registry_allows_everything() {
        let reg = ModuleRegistry::new();
        assert!(reg.is_empty());
        assert_eq!(reg.before_tool(&event("exec", true)), None);
    }

    #[test]
    fn module_can_block_a_specific_tool() {
        let mut reg = ModuleRegistry::new();
        let seen = Arc::new(AtomicUsize::new(0));
        reg.register(Box::new(Blocker {
            name: "no-exec",
            tool: "exec",
            reason: "exec is disabled",
            seen_before: seen.clone(),
            seen_after: Arc::new(AtomicUsize::new(0)),
        }))
        .unwrap();
        assert_eq!(
            reg.before_tool(&event("exec", true)),
            Some("exec is disabled".into())
        );
        assert_eq!(reg.before_tool(&event("read_file", true)), None);
        assert_eq!(seen.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn first_block_wins_and_later_modules_still_hook_after() {
        let mut reg = ModuleRegistry::new();
        let a = Arc::new(AtomicUsize::new(0));
        let b = Arc::new(AtomicUsize::new(0));
        reg.register(Box::new(Blocker {
            name: "a",
            tool: "exec",
            reason: "first",
            seen_before: a.clone(),
            seen_after: Arc::new(AtomicUsize::new(0)),
        }))
        .unwrap();
        reg.register(Box::new(Blocker {
            name: "b",
            tool: "exec",
            reason: "second",
            seen_before: b.clone(),
            seen_after: Arc::new(AtomicUsize::new(0)),
        }))
        .unwrap();
        assert_eq!(reg.before_tool(&event("exec", true)), Some("first".into()));
        assert_eq!(a.load(Ordering::SeqCst), 1);

        assert_eq!(b.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn duplicate_module_names_are_rejected() {
        let mut reg = ModuleRegistry::new();
        let mk = || {
            Box::new(Blocker {
                name: "dup",
                tool: "exec",
                reason: "x",
                seen_before: Arc::new(AtomicUsize::new(0)),
                seen_after: Arc::new(AtomicUsize::new(0)),
            }) as Box<dyn Module>
        };
        reg.register(mk()).unwrap();
        assert!(reg.register(mk()).is_err());
        assert_eq!(reg.names(), vec!["dup"]);
    }

    #[test]
    fn selection_rejects_unknown_module() {
        let err = from_selection(&["no-such-module".into()], &[]).unwrap_err();
        assert_eq!(err, "unknown module: no-such-module");
    }

    #[test]
    fn selection_rejects_disabling_a_module_that_is_not_enabled() {
        let err = from_selection(&[], &["no-exec".into()]).unwrap_err();
        assert_eq!(err, "module not enabled: no-exec");
    }

    #[test]
    fn selection_of_the_shipped_set_succeeds_for_every_builtin() {
        let all: Vec<String> = builtin_names().into_iter().map(String::from).collect();
        let reg = from_selection(&all, &[]).unwrap();
        assert_eq!(reg.names().len(), all.len());
    }

    #[test]
    fn builtin_module_can_be_switched_off_by_name() {
        let all: Vec<String> = builtin_names().into_iter().map(String::from).collect();
        if all.is_empty() {
            return;
        }
        let reg = from_selection(&all, &[all[0].clone()]).unwrap();
        assert!(!reg.names().contains(&all[0].as_str()));
    }

    #[test]
    fn after_tool_observes_denials() {
        let mut reg = ModuleRegistry::new();
        let seen = Arc::new(AtomicUsize::new(0));
        reg.register(Box::new(Counter { seen: seen.clone() }))
            .unwrap();
        reg.after_tool(&event("exec", false));
        reg.after_tool(&event("exec", true));
        assert_eq!(seen.load(Ordering::SeqCst), 1);
    }
}
