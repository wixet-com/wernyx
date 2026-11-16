pub fn port_from_env() -> anyhow::Result<u16> {
    match std::env::var("PORT") {
        Ok(value) => parse_port(Some(&value)),
        Err(std::env::VarError::NotPresent) => parse_port(None),
        Err(_) => anyhow::bail!("PORT debe ser un entero entre 1 y 65535"),
    }
}

fn parse_port(value: Option<&str>) -> anyhow::Result<u16> {
    let Some(value) = value else {
        return Ok(3000);
    };
    anyhow::ensure!(
        !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()),
        "PORT debe ser un entero entre 1 y 65535"
    );
    let port: u16 = value
        .parse()
        .map_err(|_| anyhow::anyhow!("PORT debe ser un entero entre 1 y 65535"))?;
    anyhow::ensure!(port != 0, "PORT debe ser un entero entre 1 y 65535");
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::parse_port;

    #[test]
    fn missing_port_defaults_to_3000() {
        assert_eq!(parse_port(None).unwrap(), 3000);
    }

    #[test]
    fn accepts_custom_port_and_boundaries() {
        for (input, expected) in [("4000", 4000), ("1", 1), ("65535", 65535)] {
            assert_eq!(parse_port(Some(input)).unwrap(), expected);
        }
    }

    #[test]
    fn rejects_invalid_ports_without_echoing_input() {
        for input in ["", "0", "65536", "-1", "+3000", " 3000 ", "abc", "3000.0"] {
            let error = parse_port(Some(input)).unwrap_err().to_string();
            assert_eq!(error, "PORT debe ser un entero entre 1 y 65535");
        }
    }
}
