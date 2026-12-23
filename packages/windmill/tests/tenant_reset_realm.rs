// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The tenant realm's part of a reset against a local, stateful Keycloak
//! stand-in: what a capture records, that a restore puts the realm back as
//! recorded, and the checks that stop a reset before it changes anything.

use reqwest::Url;
use sequent_core::services::keycloak::PubKeycloakAdmin;
use sequent_core::types::permissions::Permissions;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windmill::services::tenant_reset::realm::{
    capture_realm, check_caller, event_realms, orphan_event_realms, restore_realm, BaselineGroup,
    RealmBaseline, RealmTarget,
};
use windmill::tasks::migrate_realm_permissions::TEMPLATE_GROUP_GRANTS;

const REALM: &str = "tenant-11111111-1111-4111-8111-111111111111";
const CLIENT: &str = "admin-portal";

#[derive(Clone, Default)]
struct Group {
    id: String,
    name: String,
    parent: Option<String>,
    realm_roles: BTreeSet<String>,
    client_roles: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Clone, Default)]
struct User {
    id: String,
    fields: Map<String, Value>,
    created: i64,
    groups: BTreeSet<String>,
    realm_roles: BTreeSet<String>,
    client_roles: BTreeMap<String, BTreeSet<String>>,
}

/// One realm as the admin API shows it.
#[derive(Default)]
struct Realm {
    settings: Map<String, Value>,
    profile: Value,
    localization: BTreeMap<String, BTreeMap<String, String>>,
    groups: Vec<Group>,
    users: Vec<User>,
    roles: BTreeSet<String>,
    /// clientId → (id, roles).
    clients: BTreeMap<String, (String, BTreeSet<String>)>,
    /// Every realm on the server, for the realm listing.
    realms: Vec<String>,
    logouts: Vec<String>,
    next_id: u64,
    clock: i64,
}

fn page(items: Vec<Value>, query: &HashMap<String, String>) -> Value {
    let first = query.get("first").and_then(|f| f.parse().ok()).unwrap_or(0);
    let max = query
        .get("max")
        .and_then(|m| m.parse().ok())
        .unwrap_or(usize::MAX);
    Value::Array(items.into_iter().skip(first).take(max).collect())
}

fn names(roles: &BTreeSet<String>) -> Value {
    Value::Array(
        roles
            .iter()
            .map(|r| json!({"id": format!("role-{r}"), "name": r}))
            .collect(),
    )
}

fn body_names(body: &Value) -> Vec<String> {
    body.as_array()
        .map(|roles| {
            roles
                .iter()
                .filter_map(|r| r["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn email(fields: &Map<String, Value>) -> Option<String> {
    fields
        .get("email")
        .and_then(Value::as_str)
        .filter(|e| !e.is_empty())
        .map(str::to_lowercase)
}

impl Realm {
    fn new() -> Self {
        let mut realm = Realm {
            realms: vec!["master".into(), REALM.into()],
            profile: json!({"attributes": [{"name": "email"}]}),
            ..Default::default()
        };
        realm.settings.insert("realm".into(), json!(REALM));
        for (_, granted) in TEMPLATE_GROUP_GRANTS {
            realm.roles.extend(granted.iter().map(|r| r.to_string()));
        }
        realm
            .roles
            .extend(["voter".to_string(), "extra".to_string()]);
        realm.clients.insert(
            CLIENT.into(),
            ("client-uuid".into(), ["view".to_string()].into()),
        );
        realm
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}-{}", self.next_id)
    }

    fn path(&self, id: &str) -> String {
        let group = self.groups.iter().find(|g| g.id == id).unwrap();
        match &group.parent {
            Some(parent) => format!("{}/{}", self.path(parent), group.name),
            None => format!("/{}", group.name),
        }
    }

    fn group_id(&self, path: &str) -> Option<String> {
        self.groups
            .iter()
            .find(|g| self.path(&g.id) == path)
            .map(|g| g.id.clone())
    }

    fn user(&mut self, username: &str) -> &mut User {
        self.users
            .iter_mut()
            .find(|u| u.fields["username"] == username)
            .unwrap()
    }

    fn user_id(&self, username: &str) -> String {
        self.users
            .iter()
            .find(|u| u.fields["username"] == username)
            .map(|u| u.id.clone())
            .unwrap()
    }

    fn group_json(&self, group: &Group) -> Value {
        json!({
            "id": group.id,
            "name": group.name,
            "path": self.path(&group.id),
            "subGroupCount": self.groups.iter().filter(|g| g.parent.as_ref() == Some(&group.id)).count(),
        })
    }

    fn user_json(&self, user: &User) -> Value {
        let mut rep = user.fields.clone();
        rep.insert("id".into(), json!(user.id));
        rep.insert("createdTimestamp".into(), json!(user.created));
        Value::Object(rep)
    }

    /// Adds the group at `path`, its parent first.
    fn add_group(&mut self, path: &str, realm_roles: &[&str]) -> String {
        let (parent, name) = path.rsplit_once('/').unwrap();
        let parent = (!parent.is_empty()).then(|| {
            self.group_id(parent)
                .unwrap_or_else(|| self.add_group(parent, &[]))
        });
        let id = self.id("group");
        self.groups.push(Group {
            id: id.clone(),
            name: name.into(),
            parent,
            realm_roles: realm_roles.iter().map(|r| r.to_string()).collect(),
            ..Default::default()
        });
        id
    }

    fn add_user(&mut self, username: &str, groups: &[&str], realm_roles: &[&str]) -> String {
        let id = self.id("user");
        self.clock += 1;
        let groups = groups.iter().map(|p| self.group_id(p).unwrap()).collect();
        let fields = json!({
            "username": username,
            "enabled": true,
            "email": format!("{username}@example.com"),
            "emailVerified": true,
            "firstName": username,
            "lastName": "Example",
            "attributes": {"area": [format!("area-{username}")]},
            "requiredActions": [],
        });
        self.users.push(User {
            id: id.clone(),
            fields: fields.as_object().unwrap().clone(),
            created: self.clock,
            groups,
            realm_roles: realm_roles.iter().map(|r| r.to_string()).collect(),
            ..Default::default()
        });
        id
    }

    fn delete_group(&mut self, id: &str) {
        let mut gone = vec![id.to_string()];
        let mut index = 0;
        while index < gone.len() {
            let parent = gone[index].clone();
            gone.extend(
                self.groups
                    .iter()
                    .filter(|g| g.parent.as_ref() == Some(&parent))
                    .map(|g| g.id.clone()),
            );
            index += 1;
        }
        self.groups.retain(|g| !gone.contains(&g.id));
        for user in &mut self.users {
            user.groups.retain(|g| !gone.contains(g));
        }
    }

    fn create_group(&mut self, parent: Option<String>, body: &Value) -> (u16, Value) {
        let name = body["name"].as_str().unwrap().to_string();
        if self
            .groups
            .iter()
            .any(|g| g.parent == parent && g.name == name)
        {
            return (409, json!({"errorMessage": "Top level group named exists"}));
        }
        let id = self.id("group");
        self.groups.push(Group {
            id,
            name,
            parent,
            ..Default::default()
        });
        (201, Value::Null)
    }

    fn email_taken(&self, email: &str, by_other_than: &str) -> bool {
        self.users
            .iter()
            .any(|u| u.id != by_other_than && self::email(&u.fields).as_deref() == Some(email))
    }

    /// The realm and client roles mapped to a user or a group.
    fn mappings(
        &mut self,
        kind: &str,
        id: &str,
    ) -> Option<(
        &mut BTreeSet<String>,
        &mut BTreeMap<String, BTreeSet<String>>,
    )> {
        match kind {
            "groups" => self
                .groups
                .iter_mut()
                .find(|g| g.id == id)
                .map(|g| (&mut g.realm_roles, &mut g.client_roles)),
            "users" => self
                .users
                .iter_mut()
                .find(|u| u.id == id)
                .map(|u| (&mut u.realm_roles, &mut u.client_roles)),
            _ => None,
        }
    }

    fn handle(&mut self, method: &str, url: &Url, body: Value) -> (u16, Value) {
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        if url.path() == "/admin/realms" {
            let realms = self.realms.iter().map(|r| json!({"realm": r})).collect();
            return (200, Value::Array(realms));
        }
        let Some(rest) = url.path().strip_prefix(&format!("/admin/realms/{REALM}")) else {
            return (404, json!({"error": "Realm not found."}));
        };
        let segments: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
        let no_content = (204, Value::Null);
        let not_found = (404, json!({"error": "not found"}));
        match (method, segments.as_slice()) {
            ("GET", []) => (200, Value::Object(self.settings.clone())),
            ("PUT", []) => {
                for (key, value) in body.as_object().unwrap() {
                    self.settings.insert(key.clone(), value.clone());
                }
                no_content
            }
            ("GET", ["localization"]) => (200, json!(self.localization.keys().collect::<Vec<_>>())),
            ("GET", ["localization", locale]) => (
                200,
                json!(self.localization.get(*locale).cloned().unwrap_or_default()),
            ),
            ("DELETE", ["localization", locale]) => {
                self.localization.remove(*locale);
                no_content
            }
            ("POST", ["localization", locale]) => {
                let texts = serde_json::from_value(body).unwrap();
                self.localization.insert(locale.to_string(), texts);
                no_content
            }
            ("GET", ["users", "profile"]) => (200, self.profile.clone()),
            ("GET", ["groups"]) => {
                let mut top: Vec<&Group> = self
                    .groups
                    .iter()
                    .filter(|g| g.parent.is_none())
                    .filter(|g| query.get("search").is_none_or(|s| *s == g.name))
                    .collect();
                top.sort_by(|a, b| a.name.cmp(&b.name));
                let items = top.iter().map(|g| self.group_json(g)).collect();
                (200, page(items, &query))
            }
            ("POST", ["groups"]) => self.create_group(None, &body),
            ("GET", ["groups", id, "children"]) => {
                let items = self
                    .groups
                    .iter()
                    .filter(|g| g.parent.as_deref() == Some(*id))
                    .map(|g| self.group_json(g))
                    .collect();
                (200, page(items, &query))
            }
            ("POST", ["groups", id, "children"]) => self.create_group(Some(id.to_string()), &body),
            ("DELETE", ["groups", id]) => {
                self.delete_group(id);
                no_content
            }
            ("GET", [kind, id, "role-mappings"]) => {
                let clients = self.clients.clone();
                let Some((realm_roles, client_roles)) = self.mappings(kind, id) else {
                    return not_found;
                };
                let mut client_mappings = Map::new();
                for (client_id, roles) in client_roles.iter() {
                    client_mappings.insert(
                        client_id.clone(),
                        json!({"id": clients[client_id].0, "client": client_id, "mappings": names(roles)}),
                    );
                }
                (
                    200,
                    json!({"realmMappings": names(realm_roles), "clientMappings": client_mappings}),
                )
            }
            (_, [kind, id, "role-mappings", "realm"]) => {
                let known = self.roles.clone();
                let requested = body_names(&body);
                if requested.iter().any(|r| !known.contains(r)) {
                    return not_found;
                }
                let Some((roles, _)) = self.mappings(kind, id) else {
                    return not_found;
                };
                match method {
                    "GET" => (200, names(roles)),
                    "POST" => {
                        roles.extend(requested);
                        no_content
                    }
                    _ => {
                        roles.retain(|r| !requested.contains(r));
                        no_content
                    }
                }
            }
            (_, [kind, id, "role-mappings", "clients", uuid]) => {
                let Some(client_id) = self
                    .clients
                    .iter()
                    .find(|(_, (u, _))| u == uuid)
                    .map(|(c, _)| c.clone())
                else {
                    return not_found;
                };
                let requested = body_names(&body);
                let Some((_, clients)) = self.mappings(kind, id) else {
                    return not_found;
                };
                let roles = clients.entry(client_id.clone()).or_default();
                let response = match method {
                    "GET" => (200, names(roles)),
                    "POST" => {
                        roles.extend(requested);
                        no_content
                    }
                    _ => {
                        roles.retain(|r| !requested.contains(r));
                        no_content
                    }
                };
                if clients[&client_id].is_empty() {
                    clients.remove(&client_id);
                }
                response
            }
            ("GET", ["users"]) => {
                let items = self.users.iter().map(|u| self.user_json(u)).collect();
                (200, page(items, &query))
            }
            ("PUT", ["users", id]) => {
                let new_email = body.as_object().and_then(email);
                if new_email.is_some_and(|e| self.email_taken(&e, id)) {
                    return (409, json!({"errorMessage": "User exists with same email"}));
                }
                let Some(user) = self.users.iter_mut().find(|u| u.id == *id) else {
                    return not_found;
                };
                for (key, value) in body.as_object().unwrap() {
                    user.fields.insert(key.clone(), value.clone());
                }
                no_content
            }
            ("DELETE", ["users", id]) => {
                self.users.retain(|u| u.id != *id);
                no_content
            }
            ("GET", ["users", id, "groups"]) => {
                let Some(user) = self.users.iter().find(|u| u.id == *id) else {
                    return not_found;
                };
                let items = user
                    .groups
                    .iter()
                    .map(|g| json!({"id": g, "path": self.path(g)}))
                    .collect();
                (200, page(items, &query))
            }
            (_, ["users", id, "groups", group]) => {
                let Some(user) = self.users.iter_mut().find(|u| u.id == *id) else {
                    return not_found;
                };
                if method == "PUT" {
                    user.groups.insert(group.to_string());
                } else {
                    user.groups.remove(*group);
                }
                no_content
            }
            ("POST", ["users", id, "logout"]) => {
                if !self.users.iter().any(|u| u.id == *id) {
                    return not_found;
                }
                self.logouts.push(id.to_string());
                no_content
            }
            ("POST", ["partialImport"]) => {
                assert_eq!(body["ifResourceExists"], "SKIP");
                let (mut added, mut skipped) = (0, 0);
                for mut user in body["users"].as_array().cloned().unwrap_or_default() {
                    let user = user.as_object_mut().unwrap();
                    let id = user.remove("id").unwrap().as_str().unwrap().to_string();
                    let clash = self.users.iter().any(|u| {
                        u.id == id
                            || u.fields["username"] == user["username"]
                            || (email(user).is_some() && email(&u.fields) == email(user))
                    });
                    if clash {
                        skipped += 1;
                        continue;
                    }
                    self.clock += 1;
                    self.users.push(User {
                        id,
                        fields: user.clone(),
                        created: self.clock,
                        ..Default::default()
                    });
                    added += 1;
                }
                (
                    200,
                    json!({"added": added, "skipped": skipped, "overwritten": 0}),
                )
            }
            ("GET", ["roles", name]) if self.roles.contains(*name) => {
                (200, json!({"id": format!("role-{name}"), "name": name}))
            }
            ("GET", ["roles", name, "groups"]) => {
                let items = self
                    .groups
                    .iter()
                    .filter(|g| g.realm_roles.contains(*name))
                    .map(|g| self.group_json(g))
                    .collect();
                (200, items)
            }
            ("GET", ["clients"]) => {
                let found: Vec<Value> = self
                    .clients
                    .iter()
                    .filter(|(c, _)| query.get("clientId").is_none_or(|q| q == *c))
                    .map(|(c, (id, _))| json!({"id": id, "clientId": c}))
                    .collect();
                (200, Value::Array(found))
            }
            ("GET", ["clients", uuid, "roles", name]) => {
                let found = self
                    .clients
                    .values()
                    .any(|(id, roles)| id == uuid && roles.contains(*name));
                if found {
                    (
                        200,
                        json!({"id": format!("client-role-{name}"), "name": name}),
                    )
                } else {
                    not_found
                }
            }
            ("GET", _) => not_found,
            _ => (500, json!({"error": "unexpected test request"})),
        }
    }
}

/// The realm behind a loopback admin API.
struct FakeKeycloak {
    url: String,
    realm: Arc<Mutex<Realm>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

fn read_request(stream: &TcpStream) -> (String, Url, Value) {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap().to_string();
    let url = Url::parse(&format!("http://localhost{}", parts.next().unwrap())).unwrap();
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (method, url, body)
}

impl FakeKeycloak {
    fn start(realm: Realm) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let realm = Arc::new(Mutex::new(realm));
        let stop = Arc::new(AtomicBool::new(false));
        let (state, stopped) = (realm.clone(), stop.clone());
        let worker = thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        let (method, url, body) = read_request(&stream);
                        let (status, body) = state.lock().unwrap().handle(&method, &url, body);
                        let body = if body.is_null() {
                            String::new()
                        } else {
                            body.to_string()
                        };
                        write!(
                            stream,
                            "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        )
                        .unwrap();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(error) => panic!("local HTTP listener failed: {error}"),
                }
            }
        });
        Self {
            url,
            realm,
            stop,
            worker: Some(worker),
        }
    }

    fn client(&self) -> PubKeycloakAdmin {
        PubKeycloakAdmin {
            url: self.url.clone(),
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
            token_supplier: serde_json::from_value(json!({
                "access_token": "synthetic-access-token", "expires_in": 300,
                "scope": "openid", "token_type": "Bearer"
            }))
            .unwrap(),
        }
    }

    fn realm(&self) -> MutexGuard<'_, Realm> {
        self.realm.lock().unwrap()
    }
}

impl Drop for FakeKeycloak {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// A realm as the installer leaves it: template groups, an admin, two
/// voters' officials, a service account, a display name and texts.
fn installed() -> Realm {
    let mut realm = Realm::new();
    realm.add_group("/admin", &["voter"]);
    realm.add_group("/admin-light", &[]);
    realm.add_group("/trustee/east", &[]);
    let trustee = realm.group_id("/trustee").unwrap();
    realm
        .groups
        .iter_mut()
        .find(|g| g.id == trustee)
        .unwrap()
        .client_roles =
        BTreeMap::from([(CLIENT.to_string(), BTreeSet::from(["view".to_string()]))]);
    realm.add_user("admin", &["/admin"], &[]);
    realm.add_user("alice", &["/trustee/east"], &["voter"]);
    realm.add_user("carol", &["/trustee"], &[]);
    realm.add_user("service-account-windmill", &[], &[]);
    realm.user("alice").client_roles =
        BTreeMap::from([(CLIENT.to_string(), BTreeSet::from(["view".to_string()]))]);
    realm
        .settings
        .insert("displayName".into(), json!("Before import"));
    realm.localization.insert(
        "en".into(),
        [("welcome".to_string(), "Hello".to_string())].into(),
    );
    realm
}

/// What an import changes in `realm`.
fn imported(realm: &mut Realm) {
    realm.add_group("/imported/sub", &["extra"]);
    realm.add_user("bob", &["/imported/sub"], &[]);
    let carol = realm.user_id("carol");
    realm.users.retain(|u| u.id != carol);
    let east = realm.group_id("/trustee/east").unwrap();
    realm.delete_group(&east);
    let imported = realm.group_id("/imported").unwrap();
    let alice = realm.user("alice");
    // Alice takes carol's email: freeing it lets carol be recreated.
    alice
        .fields
        .insert("email".into(), json!("carol@example.com"));
    alice.fields.insert("firstName".into(), json!("Renamed"));
    alice.groups = [imported].into();
    alice.realm_roles.insert("extra".into());
    alice.client_roles.clear();
    // A group the admin doing the reset is not in.
    let light = realm.group_id("/admin-light").unwrap();
    realm
        .groups
        .iter_mut()
        .find(|g| g.id == light)
        .unwrap()
        .realm_roles
        .insert("extra".into());
    realm
        .settings
        .insert("displayName".into(), json!("After import"));
    realm.localization.insert(
        "es".into(),
        [("welcome".to_string(), "Hola".to_string())].into(),
    );
}

fn template_roles(group: &str) -> Vec<String> {
    TEMPLATE_GROUP_GRANTS
        .iter()
        .filter(|(name, _)| *name == group)
        .flat_map(|(_, roles)| roles.iter().map(|r| r.to_string()))
        .collect()
}

#[tokio::test]
async fn a_capture_records_the_realm_before_the_import() {
    let keycloak = FakeKeycloak::start(installed());
    let baseline = capture_realm(&keycloak.client(), REALM).await.unwrap();

    assert_eq!(baseline.display_name.as_deref(), Some("Before import"));
    assert_eq!(baseline.localization["en"]["welcome"], "Hello");
    let paths: Vec<&str> = baseline.groups.iter().map(|g| g.path.as_str()).collect();
    assert_eq!(
        paths,
        ["/admin", "/admin-light", "/trustee", "/trustee/east"]
    );
    let trustee = baseline
        .groups
        .iter()
        .find(|g| g.path == "/trustee")
        .unwrap();
    assert_eq!(
        trustee.client_roles.as_ref().unwrap()[CLIENT],
        vec!["view".to_string()]
    );
    let alice = baseline
        .users
        .iter()
        .find(|u| u.fields["username"] == "alice")
        .unwrap();
    assert_eq!(alice.groups, vec!["/trustee/east".to_string()]);
    assert_eq!(alice.realm_roles, vec!["voter".to_string()]);
    assert_eq!(alice.client_roles[CLIENT], vec!["view".to_string()]);
    assert_eq!(alice.fields["attributes"]["area"][0], "area-alice");
    assert!(!alice.fields.contains_key("createdTimestamp"));
    assert_eq!(baseline.users.len(), 4);
}

#[tokio::test]
async fn a_restore_puts_the_realm_back_and_keeps_the_admin() {
    let keycloak = FakeKeycloak::start(installed());
    let client = keycloak.client();
    let baseline = capture_realm(&client, REALM).await.unwrap();
    let admin = keycloak.realm().user_id("admin");
    imported(&mut keycloak.realm());

    check_caller(&client, REALM, &baseline, &admin)
        .await
        .unwrap();
    let summary = restore_realm(
        &client,
        REALM,
        RealmTarget::Recorded(&baseline),
        &admin,
        None,
    )
    .await
    .unwrap();

    assert_eq!(summary.users_deleted, vec!["bob".to_string()]);
    assert_eq!(summary.users_recreated, vec!["carol".to_string()]);
    assert_eq!(summary.groups_deleted, vec!["/imported".to_string()]);
    assert_eq!(summary.groups_created, vec!["/trustee/east".to_string()]);
    assert_eq!(summary.users_restored, 3);
    // Everyone but the admin and service accounts signs in again.
    assert_eq!(summary.sessions_ended, 2);
    let carol = keycloak.realm().user_id("carol");
    let alice = keycloak.realm().user_id("alice");
    assert_eq!(
        keycloak.realm().logouts.iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([&alice, &carol])
    );

    let after = capture_realm(&client, REALM).await.unwrap();
    assert_eq!(after.display_name, baseline.display_name);
    assert_eq!(after.localization, baseline.localization);
    let by_id = |b: &RealmBaseline| {
        let mut users = b.users.clone();
        users.sort_by(|a, b| a.id.cmp(&b.id));
        users
    };
    assert_eq!(by_id(&after), by_id(&baseline));
    let paths = |b: &RealmBaseline| b.groups.iter().map(|g| g.path.clone()).collect::<Vec<_>>();
    assert_eq!(paths(&after), paths(&baseline));
    // The template groups get their recorded roles back, plus what this
    // release grants them, and lose the one the import gave.
    let admin_group = after.groups.iter().find(|g| g.path == "/admin").unwrap();
    let mut wanted = template_roles("admin");
    wanted.push("voter".into());
    wanted.sort();
    wanted.dedup();
    assert_eq!(admin_group.realm_roles, wanted);
    let light = after
        .groups
        .iter()
        .find(|g| g.path == "/admin-light")
        .unwrap();
    let mut wanted = template_roles("admin-light");
    wanted.sort();
    assert_eq!(light.realm_roles, wanted);

    // Restoring again changes nothing.
    let again = restore_realm(
        &client,
        REALM,
        RealmTarget::Recorded(&baseline),
        &admin,
        None,
    )
    .await
    .unwrap();
    assert!(again.users_deleted.is_empty() && again.users_recreated.is_empty());
    assert!(again.groups_deleted.is_empty() && again.groups_created.is_empty());
    assert_eq!(capture_realm(&client, REALM).await.unwrap(), after);
}

#[tokio::test]
async fn without_a_record_a_restore_deletes_only_newer_users() {
    let mut realm = installed();
    let since = realm.clock + 1;
    realm.add_user("bob", &[], &[]);
    let keycloak = FakeKeycloak::start(realm);
    let admin = keycloak.realm().user_id("admin");

    let summary = restore_realm(
        &keycloak.client(),
        REALM,
        RealmTarget::Unknown,
        &admin,
        Some(since),
    )
    .await
    .unwrap();

    assert_eq!(summary.users_deleted, vec!["bob".to_string()]);
    assert_eq!(summary.sessions_ended, 2);
    assert!(summary.groups_deleted.is_empty());
    assert_eq!(keycloak.realm().users.len(), 4);
}

/// A tenant with no baseline gets a new tenant's groups and texts; of its
/// users, only those created after the first import go, and the others keep
/// their fields.
#[tokio::test]
async fn without_a_record_a_restore_gives_a_new_tenants_groups_and_texts() {
    let mut realm = installed();
    let since = realm.clock + 1;
    imported(&mut realm);
    let keycloak = FakeKeycloak::start(realm);
    let client = keycloak.client();
    let admin = keycloak.realm().user_id("admin");
    let alice = keycloak.realm().user_id("alice");
    let new_tenant = RealmBaseline {
        display_name: Some("acme".into()),
        display_name_html: None,
        localization: BTreeMap::from([(
            "en".to_string(),
            BTreeMap::from([("welcome".to_string(), "Welcome".to_string())]),
        )]),
        groups: ["/admin", "/admin-light"]
            .iter()
            .map(|path| BaselineGroup {
                path: path.to_string(),
                realm_roles: vec!["voter".into()],
                client_roles: Some(BTreeMap::new()),
            })
            .collect(),
        users: vec![],
    };
    let user = |b: &RealmBaseline, id: &str| b.users.iter().find(|u| u.id == id).cloned();
    let before = capture_realm(&client, REALM).await.unwrap();

    check_caller(&client, REALM, &new_tenant, &admin)
        .await
        .unwrap();
    let summary = restore_realm(
        &client,
        REALM,
        RealmTarget::New(&new_tenant),
        &admin,
        Some(since),
    )
    .await
    .unwrap();

    assert_eq!(summary.users_deleted, vec!["bob".to_string()]);
    assert!(summary.users_recreated.is_empty());
    assert_eq!(summary.users_restored, 0);
    assert_eq!(
        summary.groups_deleted.iter().collect::<BTreeSet<_>>(),
        BTreeSet::from([&"/imported".to_string(), &"/trustee".to_string()])
    );
    let after = capture_realm(&client, REALM).await.unwrap();
    assert_eq!(after.display_name.as_deref(), Some("acme"));
    assert_eq!(after.localization, new_tenant.localization);
    assert_eq!(
        after
            .groups
            .iter()
            .map(|g| g.path.as_str())
            .collect::<Vec<_>>(),
        ["/admin", "/admin-light"]
    );
    // Alice keeps what she had but the groups that went.
    let (was, is) = (
        user(&before, &alice).unwrap(),
        user(&after, &alice).unwrap(),
    );
    assert_eq!(is.fields, was.fields);
    assert_eq!(is.realm_roles, was.realm_roles);
    assert!(is.groups.is_empty());
}

#[tokio::test]
async fn a_recorded_user_that_cannot_be_recreated_fails_the_restore() {
    let keycloak = FakeKeycloak::start(installed());
    let client = keycloak.client();
    let baseline = capture_realm(&client, REALM).await.unwrap();
    let admin = keycloak.realm().user_id("admin");
    {
        let mut realm = keycloak.realm();
        let carol = realm.user_id("carol");
        realm.users.retain(|u| u.id != carol);
        // The admin, whom a reset never changes, took carol's username.
        realm
            .user("admin")
            .fields
            .insert("username".into(), json!("carol"));
    }

    let error = restore_realm(
        &client,
        REALM,
        RealmTarget::Recorded(&baseline),
        &admin,
        None,
    )
    .await
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("did not recreate the recorded users carol"),
        "{error}"
    );
}

#[tokio::test]
async fn the_caller_must_not_lose_access_or_email() {
    let keycloak = FakeKeycloak::start(installed());
    let client = keycloak.client();
    let baseline = capture_realm(&client, REALM).await.unwrap();
    let admin = keycloak.realm().user_id("admin");
    let alice = keycloak.realm().user_id("alice");
    let check = |user: String| {
        let (client, baseline) = (&client, &baseline);
        async move {
            check_caller(client, REALM, baseline, &user)
                .await
                .unwrap_err()
                .to_string()
        }
    };

    // Access from a group the reset deletes.
    let imported = keycloak.realm().add_group("/imported", &[]);
    keycloak
        .realm()
        .user("admin")
        .groups
        .insert(imported.clone());
    assert!(check(admin.clone())
        .await
        .contains("groups the reset deletes (/imported)"));
    keycloak.realm().delete_group(&imported);

    // A role only a surviving group gives now.
    let trustee = keycloak.realm().group_id("/trustee").unwrap();
    keycloak
        .realm()
        .groups
        .iter_mut()
        .find(|g| g.id == trustee)
        .unwrap()
        .realm_roles
        .insert("extra".into());
    let error = check(alice.clone()).await;
    assert!(
        error.contains("would lose roles") && error.contains("extra"),
        "{error}"
    );
    // Held directly too, it is kept.
    keycloak
        .realm()
        .user("alice")
        .realm_roles
        .insert("extra".into());
    check_caller(&client, REALM, &baseline, &alice)
        .await
        .unwrap();

    // Another recorded user's email.
    keycloak
        .realm()
        .user("admin")
        .fields
        .insert("email".into(), json!("Carol@example.com"));
    assert!(check(admin.clone())
        .await
        .contains("Your account uses the email carol@example.com"));
    keycloak
        .realm()
        .user("admin")
        .fields
        .insert("email".into(), json!("admin@example.com"));

    // A surviving user holds a recorded email the realm can't free.
    keycloak
        .realm()
        .user("alice")
        .fields
        .insert("email".into(), json!("carol@example.com"));
    let carol = keycloak.realm().user_id("carol");
    keycloak
        .realm()
        .user("carol")
        .fields
        .insert("email".into(), json!("new@example.com"));
    check_caller(&client, REALM, &baseline, &admin)
        .await
        .unwrap();
    keycloak
        .realm()
        .settings
        .insert("registrationEmailAsUsername".into(), json!(true));
    let error = check(admin.clone()).await;
    assert!(
        error.contains("carol@example.com") && error.contains("email as the username"),
        "{error}"
    );
    // A user the reset deletes frees its email that way.
    keycloak.realm().users.retain(|u| u.id != carol);
    let bob = keycloak.realm().add_user("bob", &[], &[]);
    keycloak.realm().users.retain(|u| u.id != alice);
    keycloak
        .realm()
        .users
        .iter_mut()
        .find(|u| u.id == bob)
        .unwrap()
        .fields
        .insert("email".into(), json!("alice@example.com"));
    check_caller(&client, REALM, &baseline, &admin)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_admin_keeps_the_roles_the_signed_package_gives_its_group() {
    // The OVCS signed packages give `/admin` these two, which the installed
    // realm's group lacks; the reset gives them back, so it doesn't refuse.
    let keycloak = FakeKeycloak::start(installed());
    let client = keycloak.client();
    let baseline = capture_realm(&client, REALM).await.unwrap();
    let admin = keycloak.realm().user_id("admin");
    let group = keycloak.realm().group_id("/admin").unwrap();
    keycloak
        .realm()
        .groups
        .iter_mut()
        .find(|g| g.id == group)
        .unwrap()
        .realm_roles
        .extend([
            Permissions::PUBLISH_ELECTION_WRITE.to_string(),
            Permissions::SIGN_GENERATE_VVPAT.to_string(),
        ]);

    check_caller(&client, REALM, &baseline, &admin)
        .await
        .unwrap();
}

#[tokio::test]
async fn only_the_tenants_event_realms_are_listed() {
    let mut realm = Realm::new();
    let event = format!("{REALM}-event-22222222-2222-4222-8222-222222222222");
    realm.realms.extend([
        event.clone(),
        "tenant-99999999-9999-4999-8999-999999999999-event-33333333-3333-4333-8333-333333333333"
            .into(),
    ]);
    let keycloak = FakeKeycloak::start(realm);
    let tenant = REALM.strip_prefix("tenant-").unwrap();

    let found = event_realms(&keycloak.client(), tenant).await.unwrap();
    assert_eq!(found, vec![event]);
}

/// sequentech/meta#15545: an import of an official event with its final-test
/// and ERT companions stopped part-way. Official and final-test realms were
/// made, only the final-test event row was written, the ERT has neither.
/// The official realm has no event and is found by its name alone.
#[tokio::test]
async fn a_half_created_triples_realms_are_found_without_their_events() {
    let mut realm = Realm::new();
    let official = format!("{REALM}-event-aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
    let final_test = format!("{REALM}-event-bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb");
    let other_tenant =
        "tenant-99999999-9999-4999-8999-999999999999-event-aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    realm
        .realms
        .extend([official.clone(), final_test.clone(), other_tenant.into()]);
    let keycloak = FakeKeycloak::start(realm);
    let tenant = REALM.strip_prefix("tenant-").unwrap();

    let found = event_realms(&keycloak.client(), tenant).await.unwrap();
    assert_eq!(
        found.iter().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from([official.clone(), final_test.clone()])
    );
    let events = BTreeSet::from(["bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".to_string()]);
    assert_eq!(orphan_event_realms(&found, tenant, &events), vec![official]);
}
