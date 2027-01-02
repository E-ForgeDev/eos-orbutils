use std::process::Command;

#[derive(Clone)]
pub struct KeymapState {
    /// The layout chosen here. Empty until then: `inputd` cannot be asked which one it uses, and
    /// on an installed system it is the one from the installation, not always "us".
    pub active: String,
    pub list: Vec<String>,
}

impl KeymapState {
    pub fn new() -> Self {
        let active = String::new();
        let mut list = vec!["us".to_string()];

        if let Ok(output) = Command::new("inputd").arg("--keymaps").output() {
            list = String::from_utf8_lossy(&output.stdout[..])
                .trim()
                .split("\n")
                .map(|s| s.to_string())
                .collect();
        }

        KeymapState { active, list }
    }

    pub fn set_active(&mut self, val: &str) -> bool {
        if let Ok(output) = Command::new("inputd").arg("-K").arg(val).status() {
            if output.success() {
                self.active = val.to_owned();
                return true;
            }
        }

        return false;
    }
}
