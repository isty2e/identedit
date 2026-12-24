use regex::Regex;

pub(crate) fn validate_replacement(pattern: &Regex, replacement: &str) -> Result<(), String> {
    // Use the same interpolation grammar as Captures::expand, including greedy
    // names and escaped dollars. Membership is independent of any one match.
    let mut missing_index = None;
    let mut missing_name = None;
    regex_automata::util::interpolate::string(
        replacement,
        |index, _| {
            if index >= pattern.captures_len() {
                missing_index = Some(index);
            }
        },
        |name| {
            let index = pattern.capture_names().position(|n| n == Some(name));
            if index.is_none() {
                missing_name = Some(name.to_owned());
            }
            index
        },
        &mut String::new(),
    );
    if let Some(group) = missing_name.or_else(|| missing_index.map(|i| i.to_string())) {
        return Err(format!(
            "Undefined capture '{group}'; use braces around a capture before a suffix, or $$ for a literal dollar"
        ));
    }
    Ok(())
}
