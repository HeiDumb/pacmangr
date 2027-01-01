use anyhow::{Context, Result, anyhow};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Launch the original pacmangr GTK application without keeping a second GUI
/// implementation in the Rust project.
pub fn run() -> Result<()> {
    let launcher = env::var_os("PACMANGR_GUI_LAUNCHER")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(local_launcher)
        .or_else(|| find_on_path("pacmangr-gui"))
        .ok_or_else(|| {
            anyhow!(
                "could not find the original pacmangr-gui launcher; put pacmangr-gui on PATH or set PACMANGR_GUI_LAUNCHER"
            )
        })?;

    let status = Command::new(&launcher)
        .status()
        .with_context(|| format!("could not start {}", launcher.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(anyhow!("pacmangr-gui exited with {status}"))
    }
}

fn local_launcher() -> Option<PathBuf> {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"));
    let launcher = project.join("pacmangr-gui");
    if launcher.is_file() {
        return Some(launcher);
    }
    let installed = env::current_exe().ok()?.parent()?.join("pacmangr-gui");
    let launcher = installed;
    launcher.is_file().then_some(launcher)
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
}
