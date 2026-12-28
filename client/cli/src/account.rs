use anyhow::{anyhow, bail, Context, Result};
use synapse_protocol::cluster::{self, valid_password, MAX_PASSWORD, MIN_PASSWORD};
use synapse_protocol::{Client, Credentials, Rejected};

const PASSWORD: &str = "SYNAPSE_PASSWORD";

fn ask(prompt: &str) -> Result<String> {
    match std::env::var(PASSWORD) {
        Ok(password) if !password.is_empty() => Ok(password),
        _ => rpassword::prompt_password(prompt).with_context(|| format!("no terminal to ask on: set {PASSWORD}")),
    }
}

pub fn new_password() -> Result<String> {
    let password = ask("New password: ")?;

    if !valid_password(&password) {
        bail!("the password needs {MIN_PASSWORD} to {MAX_PASSWORD} characters");
    }

    if ask("Repeat it: ")? != password {
        bail!("the passwords are not the same");
    }

    Ok(password)
}

pub fn valid_email(text: &str) -> Result<String> {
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
