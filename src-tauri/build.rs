use std::collections::HashMap;
use std::path::Path;

#[path = "build_support.rs"]
mod build_support;

/// Where the launcher finds the GameNest server when nothing else is set.
const DEFAULT_API_URL: &str = "https://api.gamenest.cc";

/// Built into the launcher. The test account in `api.env` is deliberately not:
/// only the live tests read it, at run time.
const BUILT_IN: [&str; 2] = ["GAMENEST_API_URL", "GAMENEST_PUBLISHABLE_KEY"];

fn main() {
    println!("cargo:rerun-if-changed=api.env");
    for name in BUILT_IN {
        println!("cargo:rerun-if-env-changed={name}");
    }

    let file = read_env_file(Path::new("api.env"));
    // Environment variables win over api.env; an empty one counts as unset.
    let value = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| file.get(name).cloned())
            .unwrap_or_default()
    };

    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    let mut url = value("GAMENEST_API_URL");
    if url.is_empty() {
        url = DEFAULT_API_URL.to_string();
    }
    if let Err(message) = build_support::check_api_url(&url, release) {
        panic!("{message}");
    }
    let key = value("GAMENEST_PUBLISHABLE_KEY");
    if key.is_empty() {
        if release {
            panic!(
                "GAMENEST_PUBLISHABLE_KEY fehlt. src-tauri/api.env.example nach src-tauri/api.env \
                 kopieren und den öffentlichen Schlüssel eintragen."
            );
        }
        println!(
            "cargo:warning=GAMENEST_PUBLISHABLE_KEY fehlt (src-tauri/api.env, siehe api.env.example): \
             Anmelden geht in diesem Bau nicht."
        );
    }

    println!("cargo:rustc-env=GAMENEST_API_URL={}", url.trim_end_matches('/'));
    println!("cargo:rustc-env=GAMENEST_PUBLISHABLE_KEY={key}");

    tauri_build::build()
}

/// Lines `NAME=value`; blank lines and `#` comments are skipped. A missing file is empty.
fn read_env_file(path: &Path) -> HashMap<String, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .filter(|(_, value)| !value.is_empty())
        .collect()
}
