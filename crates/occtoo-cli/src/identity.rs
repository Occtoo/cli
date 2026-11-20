use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use comfy_table::Table;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::output::table;

/// How the CLI is authenticated.
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Method {
    User,
    Application,
    ApiKey,
}

/// Who the CLI acts as, as far as the access token says.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    method: Method,
    user_id: Option<String>,
    email: Option<String>,
    application_id: Option<String>,
    organization: Option<Organization>,
    roles: Vec<String>,
    permissions: Vec<String>,
    /// Every claim of the access token, for what the fields above do not cover.
    claims: Option<Map<String, Value>>,
}

#[derive(Serialize)]
struct Organization {
    id: Option<String>,
    name: Option<String>,
    code: Option<String>,
}

/// Reads the claims of an access token without checking its signature. Enough to show the owner
/// of the token what is in it; never a reason to trust it.
pub fn claims(token: &str) -> Option<Map<String, Value>> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Picks the identity out of the token claims. An API key has no claims to read.
pub fn identity(method: Method, claims: Option<Map<String, Value>>) -> Identity {
    let claim = |name: &str| claims.as_ref()?.get(name);
    let text = |name: &str| claim(name)?.as_str().map(str::to_owned);
    let occtoo_user_id = || {
        text("occtoo_user_id").or_else(|| {
            claim("user_properties")?
                .get("occtoo_user_id")?
                .get("v")?
                .as_str()
                .map(str::to_owned)
        })
    };
    let organization = Organization {
        id: text("external_org_id"),
        name: text("org_name"),
        code: text("org_code"),
    };
    let permissions = [
        names(claim("permissions")),
        names(claim("scp")),
        scopes(claim("scope")),
    ]
    .into_iter()
    .find(|permissions| !permissions.is_empty())
    .unwrap_or_default();
    Identity {
        method,
        user_id: (method == Method::User)
            .then(|| occtoo_user_id().or_else(|| text("sub")))
            .flatten(),
        email: text("email"),
        application_id: (method == Method::Application)
            .then(|| text("azp").or_else(|| text("sub")))
            .flatten(),
        organization: [&organization.id, &organization.name, &organization.code]
            .iter()
            .any(|field| field.is_some())
            .then_some(organization),
        roles: names(claim("roles")),
        permissions,
        claims,
    }
}

/// The identity as a two-column table that leaves out what is not known.
pub fn identity_table(identity: &Identity) -> Table {
    let method = match identity.method {
        Method::User => "user",
        Method::Application => "application (OCCTOO_CLIENT_ID)",
        Method::ApiKey => "API key (OCCTOO_API_KEY)",
    };
    let organization = identity.organization.as_ref();
    let rows = [
        ("User id", identity.user_id.clone()),
        ("Email", identity.email.clone()),
        ("Application id", identity.application_id.clone()),
        (
            "Organization id",
            organization.and_then(|organization| organization.id.clone()),
        ),
        (
            "Organization name",
            organization.and_then(|organization| organization.name.clone()),
        ),
        (
            "Organization code",
            organization.and_then(|organization| organization.code.clone()),
        ),
        (
            "Roles",
            (!identity.roles.is_empty()).then(|| identity.roles.join(", ")),
        ),
        (
            "Permissions",
            (!identity.permissions.is_empty())
                .then(|| format!("{} (--output json lists them)", identity.permissions.len())),
        ),
        (
            "Details",
            (identity.method == Method::ApiKey)
                .then(|| "an API key does not say who or which organization it is for".to_owned()),
        ),
    ];
    let mut table = table(&["Signed in as", method]);
    table.add_rows(
        rows.into_iter()
            .filter_map(|(label, value)| value.map(|value| vec![label.to_owned(), value])),
    );
    table
}

/// The entries of a claim that lists roles or permissions, as strings or as `{key, name}` objects.
fn names(claim: Option<&Value>) -> Vec<String> {
    claim
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            entry
                .as_str()
                .or_else(|| entry.get("key")?.as_str())
                .or_else(|| entry.get("name")?.as_str())
        })
        .map(str::to_owned)
        .collect()
}

/// The entries of a space-separated `scope` claim.
fn scopes(claim: Option<&Value>) -> Vec<String> {
    claim
        .and_then(Value::as_str)
        .into_iter()
        .flat_map(str::split_whitespace)
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn map(value: Value) -> Option<Map<String, Value>> {
        value.as_object().cloned()
    }

    #[test]
    fn claims_reads_the_payload_of_a_token() {
        let payload = URL_SAFE_NO_PAD.encode(r#"{"sub":"kp_1"}"#);
        let claims = claims(&format!("header.{payload}.signature")).unwrap();
        assert_eq!(claims["sub"], "kp_1");
    }

    #[test]
    fn claims_text_that_is_not_a_token_has_none() {
        assert!(claims("not-a-token").is_none());
    }

    #[test]
    fn identity_user_token_gives_occtoo_user_organization_and_roles() {
        let identity = identity(
            Method::User,
            map(json!({
                "sub": "kp_1",
                "azp": "cli",
                "email": "ada@example.test",
                "external_org_id": "tenant-1",
                "org_code": "org_1",
                "org_name": "Acme",
                "user_properties": { "occtoo_user_id": { "v": "user-1" } },
                "roles": [{ "id": "r1", "key": "admin", "name": "Admin" }],
                "permissions": ["sources:read", "sources:write"]
            })),
        );
        assert_eq!(identity.user_id.as_deref(), Some("user-1"));
        assert_eq!(identity.application_id, None);
        let organization = identity.organization.unwrap();
        assert_eq!(organization.id.as_deref(), Some("tenant-1"));
        assert_eq!(organization.name.as_deref(), Some("Acme"));
        assert_eq!(identity.roles, ["admin"]);
        assert_eq!(identity.permissions.len(), 2);
    }

    #[test]
    fn identity_user_token_without_occtoo_id_falls_back_to_subject() {
        let identity = identity(Method::User, map(json!({ "sub": "kp_1" })));
        assert_eq!(identity.user_id.as_deref(), Some("kp_1"));
        assert!(identity.organization.is_none());
    }

    #[test]
    fn identity_application_token_gives_client_id_and_scopes() {
        let identity = identity(
            Method::Application,
            map(json!({ "azp": "app-1", "scope": "sources:read events:read" })),
        );
        assert_eq!(identity.application_id.as_deref(), Some("app-1"));
        assert_eq!(identity.user_id, None);
        assert_eq!(identity.permissions, ["sources:read", "events:read"]);
    }

    #[test]
    fn identity_table_api_key_says_what_cannot_be_known() {
        let table = identity_table(&identity(Method::ApiKey, None)).to_string();
        assert!(table.contains("API key") && table.contains("does not say"));
    }
}
