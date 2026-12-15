//! Pi startup is the credential boundary: extract one entry and inject only into the child.
use boblm_pi_driver::{McpEndpoint, PiOptions, PiSession};
use std::{io, path::Path};
use tokio::process::Command;

/// Also used by explicit live checks. `command` selects the executable, never a credential source.
pub async fn spawn(
    command: Command,
    cwd: &Path,
    state_dir: &Path,
    resume: Option<&str>,
    model: &str,
    effort: Option<&str>,
    mcp: Option<McpEndpoint<'_>>,
) -> io::Result<PiSession> {
    let own = boblm_tuning::pi_provider(model).ok_or_else(|| {
        io::Error::other(format!(
            "Pi has no provider for the model {model}. Choose a model from the BobLM catalog."
        ))
    })?;
    // The model's own provider key is required. Every other provider's key is passed when it
    // can be read, so a chat switched to the backup provider keeps working; a missing one only
    // matters when that provider is used, and Pi then reports the missing key itself.
    let mut credentials = Vec::new();
    for provider in boblm_tuning::PI_PROVIDERS {
        let key = vec![provider.api_key_env.to_owned()];
        match crate::secrets::read_secret(boblm_tuning::PI_SOPS_FILE, &key, cwd).await {
            Ok(credential) => credentials.push((provider.api_key_env, credential)),
            Err(error) if provider.id == own.id => return Err(io::Error::other(error)),
            Err(_) => {}
        }
    }
    let api_keys: Vec<(&str, &str)> = credentials
        .iter()
        .map(|(name, credential)| (*name, credential.as_str()))
        .collect();
    PiSession::spawn_command(
        command,
        PiOptions {
            cwd,
            state_dir,
            resume,
            model,
            effort,
            api_keys: &api_keys,
            mcp,
        },
    )
    .await
}
