use std::env;
use std::io::{self, IsTerminal};

#[derive(Debug, Clone, Copy)]
pub struct Styler {
    enabled: bool,
}

impl Styler {
    pub fn stdout() -> Self {
        Self {
            enabled: should_use_color(io::stdout().is_terminal()),
        }
    }

    pub fn stderr() -> Self {
        Self {
            enabled: should_use_color(io::stderr().is_terminal()),
        }
    }

    pub fn plain() -> Self {
        Self { enabled: false }
    }

    pub fn bold(self, text: impl AsRef<str>) -> String {
        self.wrap("1", text.as_ref())
    }

    pub fn dim(self, text: impl AsRef<str>) -> String {
        self.wrap("2", text.as_ref())
    }

    pub fn red_bold(self, text: impl AsRef<str>) -> String {
        self.wrap("1;31", text.as_ref())
    }

    pub fn yellow_bold(self, text: impl AsRef<str>) -> String {
        self.wrap("1;33", text.as_ref())
    }

    pub fn green_bold(self, text: impl AsRef<str>) -> String {
        self.wrap("1;32", text.as_ref())
    }

    pub fn blue_bold(self, text: impl AsRef<str>) -> String {
        self.wrap("1;34", text.as_ref())
    }

    pub fn cyan(self, text: impl AsRef<str>) -> String {
        self.wrap("36", text.as_ref())
    }

    fn wrap(self, code: &str, text: &str) -> String {
        if self.enabled {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
}

fn should_use_color(is_tty: bool) -> bool {
    if env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    if env::var_os("CLICOLOR_FORCE").is_some_and(|v| v != "0" && !v.is_empty()) {
        return true;
    }
    if env::var("TERM").is_ok_and(|t| t == "dumb") {
        return false;
    }
    is_tty
}
