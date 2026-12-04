//! `MCP_RESOURCE_URL`: identity of the MCP server as an OAuth protected resource.

use std::net::IpAddr;

use axum::http::{header, request::Parts};
use url::Url;

use crate::{configuration::required, error::ConfigError};

/// MCP server path.
pub(crate) const PATH: &str = "/mcp";
/// Protected resource metadata (RFC 9728). Served with the [`PATH`] suffix and at the root,
/// which clients try in that order.
pub(crate) const METADATA_PATH: &str = "/.well-known/oauth-protected-resource";

/// Configuration validated at startup, before accessing the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct McpConfig {
    /// Canonical URL: `aud` required in tokens and `resource` of the metadata.
    pub resource: String,
    /// `https` or `http`, to normalize the default port of `Host`.
    scheme: String,
    /// Authority (`host[:port]`) in lowercase and without the default port.
    authority: String,
    /// Metadata URL announced in `WWW-Authenticate`.
    pub metadata_url: String,
}

impl McpConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::new(&required("MCP_RESOURCE_URL")?)
    }

    /// Requires the exact canonical form: the client copies `resource` from the metadata when
    /// requesting the token, and the issuer returns it in `aud`. Any variant (uppercase, trailing
    /// slash, default port) would make the audience comparison fail.
    pub fn new(resource: &str) -> Result<Self, ConfigError> {
        let invalid = || {
            ConfigError::of(
                "MCP_RESOURCE_URL",
                "MCP_RESOURCE_URL must be the canonical URL of the MCP server, \
                 https://<host>[:port]/mcp (http only on loopback), lowercase, without \
                 default port, trailing slash, query or fragment",
            )
        };
        if resource.len() > 2048 {
            return Err(invalid());
        }
        let url = Url::parse(resource).map_err(|_| invalid())?;
        let host = url.host_str().ok_or_else(invalid)?;
        let allowed_scheme = match url.scheme() {
            "https" => true,
            "http" => is_loopback(host),
            _ => false,
        };
        if !allowed_scheme
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != PATH
            || url.as_str() != resource
        {
            return Err(invalid());
        }
        let authority = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_owned(),
        };
        Ok(Self {
            resource: resource.to_owned(),
            scheme: url.scheme().to_owned(),
            metadata_url: format!("{}://{authority}{METADATA_PATH}{PATH}", url.scheme()),
            authority,
        })
    }

    /// Whether the request is addressed to the resource authority (`:authority` in HTTP/2, `Host`
    /// in HTTP/1.1). Rejecting others protects against DNS rebinding.
    pub fn host_matches(&self, parts: &Parts) -> bool {
        let received = match parts.uri.authority() {
            Some(authority) => authority.as_str(),
            None => match parts
                .headers
                .get(header::HOST)
                .and_then(|value| value.to_str().ok())
            {
                Some(host) => host,
                None => return false,
            },
        };
        let received = received.to_ascii_lowercase();
        let default_port = if self.scheme == "https" {
            ":443"
        } else {
            ":80"
        };
        received.strip_suffix(default_port).unwrap_or(&received) == self.authority
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use axum::http::Request;

    use super::*;

    fn parts(uri: &str, host: Option<&str>) -> Parts {
        let mut request = Request::builder().uri(uri);
        if let Some(host) = host {
            request = request.header(header::HOST, host);
        }
        request.body(()).unwrap().into_parts().0
    }

    #[test]
    fn accepts_only_the_canonical_resource_url() {
        for valid in [
            "https://api.example.com/mcp",
            "https://api.example.com:8443/mcp",
            "http://localhost:8080/mcp",
            "http://127.0.0.1:8080/mcp",
            "http://[::1]:8080/mcp",
        ] {
            assert!(McpConfig::new(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "http://api.example.com/mcp",
            "https://api.example.com/mcp/",
            "https://api.example.com/",
            "https://api.example.com/other",
            "https://api.example.com/prod/mcp",
            "https://API.example.com/mcp",
            "https://api.example.com:443/mcp",
            "https://api.example.com/mcp?x=1",
            "https://api.example.com/mcp#x",
            "https://user:pass@api.example.com/mcp",
            "ftp://api.example.com/mcp",
            "api.example.com/mcp",
            "",
        ] {
            let error = McpConfig::new(invalid).unwrap_err();
            assert_eq!(error.setting(), Some("MCP_RESOURCE_URL"), "{invalid}");
            assert!(
                invalid.is_empty() || !error.to_string().contains(invalid),
                "do not repeat the received value"
            );
        }
    }

    #[test]
    fn metadata_url_inserts_the_well_known_path_before_the_resource_path() {
        let config = McpConfig::new("https://api.example.com/mcp").unwrap();
        assert_eq!(
            config.metadata_url,
            "https://api.example.com/.well-known/oauth-protected-resource/mcp"
        );
    }

    #[test]
    fn host_must_be_the_resource_authority() {
        let config = McpConfig::new("https://api.example.com/mcp").unwrap();
        assert!(config.host_matches(&parts("/mcp", Some("api.example.com"))));
        assert!(config.host_matches(&parts("/mcp", Some("API.example.com:443"))));
        assert!(config.host_matches(&parts("https://api.example.com/mcp", None)));
        assert!(!config.host_matches(&parts("/mcp", Some("evil.example"))));
        assert!(!config.host_matches(&parts("/mcp", Some("api.example.com:8443"))));
        assert!(!config.host_matches(&parts("/mcp", Some("api.example.com.evil.example"))));
        assert!(!config.host_matches(&parts("/mcp", None)));

        let local = McpConfig::new("http://localhost:8080/mcp").unwrap();
        assert!(local.host_matches(&parts("/mcp", Some("localhost:8080"))));
        assert!(!local.host_matches(&parts("/mcp", Some("localhost"))));
        assert!(!local.host_matches(&parts("/mcp", Some("127.0.0.1:8080"))));
    }
}
