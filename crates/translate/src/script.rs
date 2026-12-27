use crate::shell::{is_identifier, Values};

pub const CMD: &str = r#"sy_cmd "$RUNNER_TEMP/step""#;
pub const POWERSHELL: &str = r#"sy_powershell "$RUNNER_TEMP/step.ps1""#;
pub const PLAIN_BASH: &str = r#"sy_bash "$RUNNER_TEMP/step.sh" plain"#;

pattern!(ABSOLUTE, r"^(?:/|[A-Za-z]:)");

pub fn absolute(path: &str) -> bool {
    ABSOLUTE.is_match(path)
}

pub fn container_image(image: &str) -> String {
    format!("the container image {image}")
}

pub fn exportable(values: &Values) -> Vec<String> {
    values
        .iter()
        .filter(|(name, _)| is_identifier(name))
        .map(|(name, value)| format!("export {name}={}", value.word()))
        .collect()
}

pub fn script_lines(file: &str, content: &str, exports: &[String], directory: &str, line: &str) -> Vec<String> {
    let mut lines = vec![format!(r#"printf '%s\n' {content} > "$RUNNER_TEMP/{file}""#), "(".to_string()];

    lines.extend_from_slice(exports);
    lines.push(format!("cd {directory} && {line}"));
    lines.push(") || sy_rc=$?".to_string());

    lines
}
