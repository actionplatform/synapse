use std::fs;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Context, Result};
use synapse_protocol::cluster::{self, valid_password, MAX_PASSWORD, MIN_PASSWORD};
use synapse_protocol::{Client, Credentials, Rejected};
use synapse_server::{local_key_file, Mail, Smtp};

const PASSWORD: &str = "SYNAPSE_PASSWORD";
const DEFAULT_PORT: u16 = 7878;
const SMTP_PORT: u16 = 587;

fn ask(prompt: &str) -> Result<String> {
    match std::env::var(PASSWORD) {
        Ok(password) if !password.is_empty() => Ok(password),
        _ => rpassword::prompt_password(prompt).with_context(|| format!("no terminal to ask on: set {PASSWORD}")),
    }
}

fn new_password() -> Result<String> {
    let password = ask("New password: ")?;

    if !valid_password(&password) {
        bail!("the password needs {MIN_PASSWORD} to {MAX_PASSWORD} characters");
    }

    if ask("Repeat it: ")? != password {
        bail!("the passwords are not the same");
    }

    Ok(password)
}

fn valid_email(text: &str) -> Result<String> {
    cluster::email(text).ok_or_else(|| anyhow!("{text} is not an email address"))
}

pub fn create(server: &str, email: String, token: Option<String>) -> Result<()> {
    let email = valid_email(&email)?;

    if token.as_ref().is_some_and(|token| !cluster::valid_admin(token)) {
        bail!("not an admin token");
    }

    let token = token.unwrap_or_else(cluster::create_token);
    let password = new_password()?;

    if let Err(error) = Client::new(server, &token)?.create_cluster(&Credentials { email, password }) {
        if !error.is::<Rejected>() {
            eprintln!("the server may have created the cluster. Repeat the command with --token {token}");
        }

        return Err(error);
    }

    println!("admin token  {token}");
    println!("join token   {}", cluster::join_token(&token));
    eprintln!("\nSave the admin token now: it cannot be shown again. Give machines only the join token.");

    Ok(())
}

pub fn sign_in(server: &str, email: String) -> Result<()> {
    let owner = Credentials {
        email: valid_email(&email)?,
        password: ask("Password: ")?,
    };

    println!("{}", Client::new(server, "")?.sign_in(&owner)?.token);

    Ok(())
}

pub fn join_token(server: &str, token: &str) -> Result<()> {
    if cluster::valid_session(token) {
        println!("{}", Client::new(server, token)?.cluster()?.join_token);

        return Ok(());
    }

    if !cluster::valid_admin(token) {
        bail!("not an admin token: create a cluster with `synapse token`");
    }

    println!("{}", cluster::join_token(token));

    Ok(())
}

fn port(server: &str) -> u16 {
    server
        .trim_end_matches('/')
        .rsplit(':')
        .next()
        .and_then(|port| port.parse().ok())
        .unwrap_or(DEFAULT_PORT)
}

pub fn reset(server: &str, email: String, key_file: Option<PathBuf>) -> Result<()> {
    let email = valid_email(&email)?;

    let file = match key_file {
        Some(file) => file,
        None => {
            let home = std::env::home_dir().ok_or_else(|| anyhow!("no home directory, pass --key-file"))?;

            local_key_file(&home.join(".synapse"), port(server))
        }
    };

    let key = fs::read_to_string(&file).with_context(|| {
        format!("could not read {}: run this on the machine of the server, as its user", file.display())
    })?;

    let password = new_password()?;

    Client::new(server, "")?.reset_password(key.trim(), &Credentials { email, password })?;
    println!("the password was changed and every session ended");

    Ok(())
}

/// The mail server in the environment, or nothing when none is set.
pub fn mail(read: impl Fn(&str) -> Option<String>) -> Result<Option<Mail>> {
    let get = |name: &str| read(name).filter(|value| !value.is_empty());
    let need = |name: &str| get(name).ok_or_else(|| anyhow!("SYNAPSE_SMTP_HOST is set, so {name} is needed too"));

    let Some(host) = get("SYNAPSE_SMTP_HOST") else {
        return Ok(None);
    };

    let login = match (get("SYNAPSE_SMTP_USER"), get("SYNAPSE_SMTP_PASSWORD")) {
        (Some(user), Some(password)) => Some((user, password)),
        (None, None) => None,
        _ => bail!("SYNAPSE_SMTP_USER and SYNAPSE_SMTP_PASSWORD go together"),
    };

    let smtp = Smtp {
        host,
        port: match get("SYNAPSE_SMTP_PORT") {
            Some(port) => port.parse().context("SYNAPSE_SMTP_PORT is not a port")?,
            None => SMTP_PORT,
        },
        login,
        from: need("SYNAPSE_SMTP_FROM")?,
    };

    Mail::smtp(&need("SYNAPSE_DASHBOARD_URL")?, smtp).map(Some).map_err(|error| anyhow!(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured(values: &[(&str, &str)]) -> Result<bool> {
        let read = |name: &str| values.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string());

        mail(read).map(|mail| mail.is_some())
    }

    #[test]
    fn the_mail_server_is_complete_or_absent() {
        let host = ("SYNAPSE_SMTP_HOST", "smtp.example.com");
        let from = ("SYNAPSE_SMTP_FROM", "Synapse <synapse@example.com>");
        let dashboard = ("SYNAPSE_DASHBOARD_URL", "https://synapse.example.com");

        assert!(!configured(&[]).unwrap());
        assert!(!configured(&[("SYNAPSE_SMTP_HOST", "")]).unwrap());
        assert!(configured(&[host, from, dashboard]).unwrap());
        assert!(configured(&[host, from]).is_err());
        assert!(configured(&[host, dashboard]).is_err());
        assert!(configured(&[host, from, dashboard, ("SYNAPSE_SMTP_USER", "ana")]).is_err());
        assert!(configured(&[host, from, dashboard, ("SYNAPSE_SMTP_PORT", "mail")]).is_err());
    }

    #[test]
    fn the_key_file_follows_the_port_of_the_server() {
        assert_eq!(port("http://127.0.0.1:9000/"), 9000);
        assert_eq!(port("http://127.0.0.1"), DEFAULT_PORT);
    }
}
