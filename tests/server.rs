//! Drives the whole router the way a sync client and the web UI do.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine as _;
use chrono::Datelike as _;
use davit::{App, State, auth, config::Config, db};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct Server {
    app: Router,
    state: State,
    basic: String,
    dir: std::path::PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const PASSWORD: &str = "correct horse battery";

fn server() -> Server {
    server_with(|_| {})
}

fn server_with(adjust: impl FnOnce(&mut Config)) -> Server {
    let dir = std::env::temp_dir().join(format!("davit-it-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let conn = db::open(&dir.join("davit.db")).unwrap();
    let uid = db::create_user(&conn, "ada", &auth::hash_password(PASSWORD).unwrap(), false).unwrap();
    db::create_user(&conn, "bob", "x", false).unwrap();
    let (shown, hash) = auth::new_app_password();
    db::create_app_password(&conn, uid, "phone", &hash).unwrap();
    let mut cfg = Config::for_tests(dir.clone());
    adjust(&mut cfg);
    let state = App::new(cfg, conn);
    let basic = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("ada:{shown}")));
    Server { app: davit::router(state.clone()), state, basic, dir }
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", self.body))
    }
    fn etag(&self) -> String {
        self.headers[header::ETAG].to_str().unwrap().to_string()
    }
}

impl Server {
    async fn send(&self, req: Request<Body>) -> Reply {
        let res = self.app.clone().oneshot(req).await.unwrap();
        let (parts, body) = res.into_parts();
        let bytes = body.collect().await.unwrap().to_bytes();
        Reply { status: parts.status, headers: parts.headers, body: String::from_utf8_lossy(&bytes).into_owned() }
    }

    /// A sync-client request, signed in with the sync password.
    async fn dav(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
        let mut req = Request::builder().method(method).uri(path).header(header::AUTHORIZATION, &self.basic);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        self.send(req.body(Body::from(body.to_string())).unwrap()).await
    }

    async fn login(&self) -> String {
        let r = self.api("POST", "/api/login", "", json!({ "username": "ada", "password": PASSWORD })).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        let cookie = r.headers[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        cookie.split(';').next().unwrap().to_string()
    }

    async fn api(&self, method: &str, path: &str, cookie: &str, body: Value) -> Reply {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, cookie)
            .header("x-davit", "1")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(if body.is_null() { String::new() } else { body.to_string() }))
            .unwrap();
        self.send(req).await
    }
}

const BOOK: &str = "/dav/addressbooks/ada/contacts/";

const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:-//Phone//EN\r\nUID:card-1\r\nFN:Ada Lovelace\r\nN:Lovelace;Ada;;;\r\nTEL;TYPE=CELL:+1 555 0100\r\nX-PHONE-ONLY;WEIRD=\"a;b\":keep me, exactly\r\nitem1.X-ABDATE:2020-01-02\r\nitem1.X-ABLabel:_$!<Anniversary>!$_\r\nEND:VCARD\r\n";

fn propfind(props: &str) -> String {
    format!(r#"<?xml version="1.0"?><propfind xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav"><prop>{props}</prop></propfind>"#)
}

#[tokio::test]
async fn discovery_the_way_davx5_does_it() {
    let s = server();
    let r = s.send(Request::builder().uri("/.well-known/carddav").body(Body::empty()).unwrap()).await;
    assert_eq!(r.status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(r.headers[header::LOCATION], "/dav/");

    let r = s.send(Request::builder().method("PROPFIND").uri("/dav/").body(Body::empty()).unwrap()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert!(r.headers[header::WWW_AUTHENTICATE].to_str().unwrap().starts_with("Basic"));

    let r = s.send(Request::builder().method("OPTIONS").uri("/dav/").body(Body::empty()).unwrap()).await;
    assert!(r.headers["dav"].to_str().unwrap().contains("addressbook"));

    let r = s.dav("PROPFIND", "/dav/", &[("depth", "0")], &propfind("<current-user-principal/>")).await;
    assert_eq!(r.status.as_u16(), 207, "{}", r.body);
    assert!(r.body.contains("<D:current-user-principal><D:href>/dav/principals/ada/</D:href>"), "{}", r.body);

    let r = s.dav("PROPFIND", "/dav/principals/ada/", &[("depth", "0")], &propfind("<C:addressbook-home-set/><x:made-up-property xmlns:x=\"urn:example:nobody\"/>")).await;
    assert!(r.body.contains("<C:addressbook-home-set><D:href>/dav/addressbooks/ada/</D:href>"), "{}", r.body);
    assert!(r.body.contains("404 Not Found"), "an unknown property is reported, not an error: {}", r.body);

    let r = s
        .dav("PROPFIND", "/dav/addressbooks/ada/", &[("depth", "1")], &propfind("<resourcetype/><displayname/><sync-token/><C:supported-address-data/><supported-report-set/>"))
        .await;
    assert!(r.body.contains("<D:href>/dav/addressbooks/ada/contacts/</D:href>"), "{}", r.body);
    assert!(r.body.contains("<C:addressbook/>") && r.body.contains("<D:displayname>Contacts</D:displayname>"));
    assert!(r.body.contains("urn:x-davit:sync:") && r.body.contains("<D:sync-collection/>"));
}

#[tokio::test]
async fn only_the_sync_password_and_only_your_own_tree() {
    let s = server();
    let account = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("ada:{PASSWORD}")));
    let r = s
        .send(Request::builder().method("PROPFIND").uri("/dav/").header(header::AUTHORIZATION, account).body(Body::empty()).unwrap())
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "the account password does not sync");
    let r = s.dav("PROPFIND", "/dav/addressbooks/bob/", &[], "").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = s.dav("GET", "/dav/addressbooks/bob/contacts/x.vcf", &[], "").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn upload_download_and_conditions() {
    let s = server();
    let path = format!("{BOOK}card-1.vcf");
    let r = s.dav("PUT", &path, &[("if-none-match", "*"), ("content-type", "text/vcard")], CARD).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let etag = r.etag();

    let r = s.dav("GET", &path, &[], "").await;
    assert_eq!(r.body, CARD, "returned byte for byte");
    assert_eq!(r.etag(), etag);

    let r = s.dav("PUT", &path, &[("if-none-match", "*")], CARD).await;
    assert_eq!(r.status, StatusCode::PRECONDITION_FAILED);
    let changed = CARD.replace("0100", "0199");
    let r = s.dav("PUT", &path, &[("if-match", "\"stale\"")], &changed).await;
    assert_eq!(r.status, StatusCode::PRECONDITION_FAILED);
    let r = s.dav("PUT", &path, &[("if-match", &etag)], &changed).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_ne!(r.etag(), etag);

    let r = s.dav("PUT", &format!("{BOOK}other.vcf"), &[], CARD).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "same UID under another name");
    assert!(r.body.contains("no-uid-conflict"));
    let r = s.dav("PUT", &format!("{BOOK}bad.vcf"), &[], "not a card").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(r.body.contains("valid-address-data"));
}

#[tokio::test]
async fn incremental_sync() {
    let s = server();
    let sync = |token: &str| {
        format!(r#"<sync-collection xmlns="DAV:"><sync-token>{token}</sync-token><sync-level>1</sync-level><prop><getetag/></prop></sync-collection>"#)
    };
    let token_of = |body: &str| body.split("<D:sync-token>").nth(1).unwrap().split('<').next().unwrap().to_string();

    s.dav("PUT", &format!("{BOOK}a.vcf"), &[], &CARD.replace("card-1", "a")).await;
    s.dav("PUT", &format!("{BOOK}b.vcf"), &[], &CARD.replace("card-1", "b")).await;
    let r = s.dav("REPORT", BOOK, &[], &sync("")).await;
    assert_eq!(r.status.as_u16(), 207, "{}", r.body);
    assert_eq!(r.body.matches("<D:response>").count(), 2);
    let t1 = token_of(&r.body);

    let r = s.dav("REPORT", BOOK, &[], &sync(&t1)).await;
    assert_eq!(r.body.matches("<D:response>").count(), 0, "nothing changed");

    s.dav("DELETE", &format!("{BOOK}a.vcf"), &[], "").await;
    s.dav("PUT", &format!("{BOOK}c.vcf"), &[], &CARD.replace("card-1", "c")).await;
    let r = s.dav("REPORT", BOOK, &[], &sync(&t1)).await;
    assert!(r.body.contains("c.vcf</D:href><D:propstat>"), "{}", r.body);
    assert!(r.body.contains("a.vcf</D:href><D:status>HTTP/1.1 404 Not Found"), "{}", r.body);
    assert!(!r.body.contains("b.vcf"));
    assert_ne!(token_of(&r.body), t1);

    // A token from another book, or from before a full restore (another
    // epoch), makes the client start over.
    for stale in ["urn:x-davit:sync:999-1".to_string(), t1.replace(&s.state.sync_epoch, "0123456789ab")] {
        let r = s.dav("REPORT", BOOK, &[], &sync(&stale)).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{stale}");
        assert!(r.body.contains("valid-sync-token"));
    }

    let multiget = format!(
        r#"<C:addressbook-multiget xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav"><prop><getetag/><C:address-data/></prop><href>{BOOK}b.vcf</href><href>{BOOK}gone.vcf</href></C:addressbook-multiget>"#
    );
    let r = s.dav("REPORT", BOOK, &[], &multiget).await;
    assert!(r.body.contains("UID:b") && r.body.contains("gone.vcf</D:href><D:status>HTTP/1.1 404"), "{}", r.body);

    // The deleted card is recoverable.
    let conn = s.state.db.lock();
    let book = db::books(&conn, 1).unwrap()[0].id;
    let trash = db::trash(&conn, book).unwrap();
    assert_eq!(trash.len(), 1);
    assert!(trash[0].source.starts_with("sync"));
}

#[tokio::test]
async fn a_contact_with_only_a_display_name_can_be_edited() {
    let s = server();
    let path = format!("{BOOK}card-fn.vcf");
    s.dav("PUT", &path, &[], "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:fn-only\r\nFN:Wes Lane\r\nEND:VCARD\r\n").await;
    let cookie = s.login().await;
    let session = s.api("GET", "/api/session", &cookie, Value::Null).await.json();
    let book = session["books"][0]["id"].as_i64().unwrap();
    let list = s.api("GET", &format!("/api/books/{book}/contacts"), &cookie, Value::Null).await.json();
    let id = list["contacts"][0]["id"].as_i64().unwrap();
    let mut got = s.api("GET", &format!("/api/contacts/{id}"), &cookie, Value::Null).await.json();
    got["contact"]["notes"] = json!("Met at the fair");
    let r = s.api("PUT", &format!("/api/contacts/{id}"), &cookie, json!({ "etag": got["etag"], "contact": got["contact"] })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let synced = s.dav("GET", &path, &[], "").await.body;
    assert!(synced.contains("FN:Wes Lane\r\n") && synced.contains("NOTE:Met at the fair\r\n"), "{synced}");
}

#[tokio::test]
async fn web_edit_keeps_what_the_phone_wrote() {
    let s = server();
    let path = format!("{BOOK}card-1.vcf");
    s.dav("PUT", &path, &[], CARD).await;
    let cookie = s.login().await;

    let session = s.api("GET", "/api/session", &cookie, Value::Null).await.json();
    let book = session["books"][0]["id"].as_i64().unwrap();
    let list = s.api("GET", &format!("/api/books/{book}/contacts"), &cookie, Value::Null).await.json();
    assert_eq!(list["contacts"][0]["name"], "Ada Lovelace");
    let id = list["contacts"][0]["id"].as_i64().unwrap();

    let mut got = s.api("GET", &format!("/api/contacts/{id}"), &cookie, Value::Null).await.json();
    assert_eq!(got["contact"]["dates"][0]["type"], "anniversary");
    let etag = got["etag"].as_str().unwrap().to_string();
    got["contact"]["phones"][0]["value"] = json!("+1 555 0142");
    got["contact"]["emails"] = json!([{ "type": "work", "value": "ada@example.com" }]);
    let body = json!({ "etag": etag, "contact": got["contact"] });
    let r = s.api("PUT", &format!("/api/contacts/{id}"), &cookie, body.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);

    let synced = s.dav("GET", &path, &[], "").await.body;
    assert!(synced.contains("TEL;TYPE=CELL:+1 555 0142\r\n"), "{synced}");
    assert!(synced.contains("EMAIL;TYPE=WORK:ada@example.com\r\n"), "{synced}");
    for kept in ["PRODID:-//Phone//EN\r\n", "X-PHONE-ONLY;WEIRD=\"a;b\":keep me, exactly\r\n", "item1.X-ABDATE:2020-01-02\r\n", "item1.X-ABLabel:_$!<Anniversary>!$_\r\n"] {
        assert!(synced.contains(kept), "lost {kept:?} in {synced}");
    }

    // Saving again from the stale copy must not overwrite.
    let r = s.api("PUT", &format!("/api/contacts/{id}"), &cookie, body).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.json()["conflict"], true);

    // Delete in the web UI, and the phone learns about it; undo brings it back.
    let r = s.api("POST", &format!("/api/books/{book}/delete"), &cookie, json!({ "ids": [id] })).await.json();
    assert_eq!(s.dav("GET", &path, &[], "").await.status, StatusCode::NOT_FOUND);
    s.api("POST", &format!("/api/books/{book}/trash/restore"), &cookie, json!({ "ids": r["trash"] })).await;
    assert_eq!(s.dav("GET", &path, &[], "").await.body, synced);
}

#[tokio::test]
async fn web_requests_need_a_session_and_the_cross_site_header() {
    let s = server();
    let r = s.api("GET", "/api/session", "", Value::Null).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let cookie = s.login().await;
    let no_header = Request::builder()
        .method("POST")
        .uri("/api/logout")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(s.send(no_header).await.status, StatusCode::FORBIDDEN);
    let cross = Request::builder()
        .method("POST")
        .uri("/api/logout")
        .header(header::COOKIE, &cookie)
        .header("x-davit", "1")
        .header(header::HOST, "contacts.example.com")
        .header(header::ORIGIN, "https://evil.example.net")
        .body(Body::empty())
        .unwrap();
    assert_eq!(s.send(cross).await.status, StatusCode::FORBIDDEN);
    let r = s.api("GET", "/api/health", "", Value::Null).await;
    assert!(r.headers.contains_key(header::CONTENT_SECURITY_POLICY));
    assert_eq!(s.api("POST", "/api/logout", &cookie, Value::Null).await.status, StatusCode::OK);
    assert_eq!(s.api("GET", "/api/session", &cookie, Value::Null).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wrong_passwords_lock_out() {
    let s = server();
    for _ in 0..6 {
        let r = s.api("POST", "/api/login", "", json!({ "username": "ada", "password": "wrong wrong wrong" })).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    }
    let r = s.api("POST", "/api/login", "", json!({ "username": "ada", "password": PASSWORD })).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS, "even the right password waits");
    // The phone is not locked out by wrong guesses on the website.
    assert_eq!(s.dav("PROPFIND", "/dav/", &[], "").await.status.as_u16(), 207);
}

#[tokio::test]
async fn a_phone_with_an_old_password_does_not_lock_the_website() {
    let s = server();
    let stale = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode("ada:aaaaa-bbbbb-ccccc-ddddd-eeeee"));
    let mut last = StatusCode::OK;
    for _ in 0..8 {
        let req = Request::builder().method("PROPFIND").uri("/dav/").header(header::AUTHORIZATION, &stale).body(Body::empty()).unwrap();
        last = s.send(req).await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    s.login().await;
}

#[tokio::test]
async fn import_labels_merge_and_export() {
    let s = server();
    let cookie = s.login().await;
    let book = s.api("GET", "/api/session", &cookie, Value::Null).await.json()["books"][0]["id"].as_i64().unwrap();
    let file = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Grace Hopper\r\nN:Hopper;Grace;;;\r\nEMAIL:grace@example.com\r\nCATEGORIES:myContacts,Navy\r\nEND:VCARD\r\nBEGIN:VCARD\r\nVERSION:2.1\r\nN:Hopper;Grace\r\nTEL;CELL:555 0101\r\nEMAIL:GRACE@example.com\r\nEND:VCARD\r\nBEGIN:VCARD\r\nbroken\r\n";
    let req = Request::builder()
        .method("POST")
        .uri(format!("/api/books/{book}/import?label=Imported"))
        .header(header::COOKIE, &cookie)
        .header("x-davit", "1")
        .body(Body::from(file))
        .unwrap();
    let r = s.send(req).await.json();
    assert_eq!((r["created"].as_i64(), r["failedCount"].as_i64()), (Some(2), Some(1)), "{r}");

    let list = s.api("GET", &format!("/api/books/{book}/contacts"), &cookie, Value::Null).await.json();
    assert_eq!(list["labels"], json!(["Imported", "Navy"]), "myContacts is dropped");
    let dupes = s.api("GET", &format!("/api/books/{book}/duplicates"), &cookie, Value::Null).await.json();
    let group = dupes["groups"][0].clone();
    assert_eq!(group.as_array().unwrap().len(), 2);
    let merged = s.api("POST", &format!("/api/books/{book}/merge"), &cookie, json!({ "ids": group })).await.json();
    let c = s.api("GET", &format!("/api/contacts/{}", merged["id"]), &cookie, Value::Null).await.json();
    assert_eq!(c["contact"]["emails"].as_array().unwrap().len(), 1);
    assert_eq!(c["contact"]["phones"][0]["value"], "555 0101");

    let out = s.api("GET", &format!("/api/books/{book}/export"), &cookie, Value::Null).await;
    assert_eq!(out.body.matches("BEGIN:VCARD").count(), 1);
    assert!(out.headers[header::CONTENT_DISPOSITION].to_str().unwrap().contains(".vcf"));
}

#[tokio::test]
async fn linked_photos_are_counted_and_never_fetched_from_inside() {
    let s = server();
    let cookie = s.login().await;
    let book = s.api("GET", "/api/session", &cookie, Value::Null).await.json()["books"][0]["id"].as_i64().unwrap();
    // One photo as a link to a loopback address, one contact without a photo.
    let file = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Linked Photo\r\nPHOTO:https://127.0.0.1/p.jpg\r\nEND:VCARD\r\nBEGIN:VCARD\r\nVERSION:3.0\r\nFN:No Photo\r\nEND:VCARD\r\n";
    let req = Request::builder()
        .method("POST")
        .uri(format!("/api/books/{book}/import"))
        .header(header::COOKIE, &cookie)
        .header("x-davit", "1")
        .body(Body::from(file))
        .unwrap();
    assert_eq!(s.send(req).await.json()["created"], json!(2));
    let links = format!("/api/books/{book}/photo-links");
    assert_eq!(s.api("GET", &links, &cookie, Value::Null).await.json()["count"], json!(1));

    // The download refuses an address that is not on the public internet,
    // says so, and leaves the card as it was.
    let r = s.api("POST", &format!("{links}/fetch"), &cookie, json!({ "after": 0 })).await.json();
    assert_eq!((r["saved"].as_i64(), r["next"].is_null()), (Some(0), true), "{r}");
    assert_eq!(r["failed"][0]["name"], json!("Linked Photo"), "{r}");
    assert_eq!(s.api("GET", &links, &cookie, Value::Null).await.json()["count"], json!(1));
}

#[tokio::test]
async fn bodies_are_not_read_before_sign_in_and_are_capped_after() {
    let s = server();
    let big = "x".repeat(2 * 1024 * 1024);
    // No password: refused without the body mattering.
    let req = Request::builder().method("PROPFIND").uri(BOOK).body(Body::from(big.clone())).unwrap();
    assert_eq!(s.send(req).await.status, StatusCode::UNAUTHORIZED);
    // Signed in: XML over the cap is refused, as is a contact over its own cap.
    assert_eq!(s.dav("PROPFIND", BOOK, &[("Depth", "0")], &big).await.status, StatusCode::PAYLOAD_TOO_LARGE);
    let huge = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:big\r\nFN:Big\r\nNOTE:{}\r\nEND:VCARD\r\n", "x".repeat(11 * 1024 * 1024));
    let r = s.dav("PUT", &format!("{BOOK}big.vcf"), &[], &huge).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(r.body.contains("max-resource-size"), "{}", r.body);
    // The sign-in form takes a small body only.
    let r = s.api("POST", "/api/login", "", json!({ "username": "ada", "password": "x".repeat(40_000) })).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn a_lockout_follows_the_guesser_not_the_account() {
    // Behind a proxy, so each request can come from a different address.
    let s = server_with(|c| c.trusted_proxies = vec![davit::config::Net::parse("127.0.0.1").unwrap()]);
    let login = |from: &'static str, password: &'static str| {
        let req = Request::builder()
            .method("POST")
            .uri("/api/login")
            .header("x-davit", "1")
            .header("x-forwarded-for", from)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "username": "ada", "password": password }).to_string()))
            .unwrap();
        s.send(req)
    };
    for _ in 0..6 {
        assert_eq!(login("192.0.2.66", "wrong wrong wrong").await.status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(login("192.0.2.66", PASSWORD).await.status, StatusCode::TOO_MANY_REQUESTS, "the guesser waits");
    assert_eq!(login("192.0.2.7", PASSWORD).await.status, StatusCode::OK, "the owner, elsewhere, is not locked out");
}

#[tokio::test]
async fn propfind_details_follow_the_rfc() {
    let s = server();
    s.dav("PUT", &format!("{BOOK}a.vcf"), &[], CARD).await;
    // No Depth header means the collection and what is in it.
    let r = s.dav("PROPFIND", BOOK, &[], "").await;
    assert!(r.body.contains("a.vcf"), "{}", r.body);
    assert!(!s.dav("PROPFIND", BOOK, &[("Depth", "0")], "").await.body.contains("a.vcf"));
    // The folders above the account answer under their own address.
    let r = s.dav("PROPFIND", "/dav/principals/", &[("Depth", "1")], "").await;
    assert!(r.body.contains("<D:href>/dav/principals/</D:href>") && r.body.contains("/dav/principals/ada/"), "{}", r.body);
    assert!(!r.body.contains("bob"), "other accounts are not listed");
    // A property name that could not be written back is ignored, and the answer stays well-formed.
    let ask = r#"<propfind xmlns="DAV:"><prop><getetag/><a"b/></prop></propfind>"#;
    let r = s.dav("PROPFIND", &format!("{BOOK}a.vcf"), &[("Depth", "0")], ask).await;
    assert!(r.status.as_u16() == 400 || (r.body.contains("getetag") && !r.body.contains("a\"b")), "{}", r.body);
}

#[tokio::test]
async fn only_vcard_3_is_offered_and_4_can_be_converted() {
    let s = server();
    let ask = r#"<propfind xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav"><prop><C:supported-address-data/></prop></propfind>"#;
    let r = s.dav("PROPFIND", BOOK, &[("Depth", "0")], ask).await;
    assert!(r.body.contains("version=\"3.0\"") && !r.body.contains("4.0"), "{}", r.body);

    // A phone that still writes 4.0 is accepted, and its card kept as sent.
    let four = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:four\r\nFN:Four Point Oh\r\nBDAY:--0229\r\nTEL;PREF=1:+1 555 0111\r\nX-KEEP:this\r\nEND:VCARD\r\n";
    assert_eq!(s.dav("PUT", &format!("{BOOK}four.vcf"), &[], four).await.status, StatusCode::CREATED);
    s.dav("PUT", &format!("{BOOK}a.vcf"), &[], CARD).await;
    assert_eq!(s.dav("GET", &format!("{BOOK}four.vcf"), &[], "").await.body, four);

    let cookie = s.login().await;
    let book = s.api("GET", "/api/session", &cookie, Value::Null).await.json()["books"][0]["id"].as_i64().unwrap();
    let path = format!("/api/books/{book}/vcard4");
    assert_eq!(s.api("GET", &path, &cookie, Value::Null).await.json()["count"], json!(1));
    assert_eq!(s.api("POST", &path, &cookie, json!({})).await.json()["converted"], json!(1));
    assert_eq!(s.api("GET", &path, &cookie, Value::Null).await.json()["count"], json!(0));
    let now = s.dav("GET", &format!("{BOOK}four.vcf"), &[], "").await.body;
    assert!(now.contains("VERSION:3.0") && now.contains("BDAY;X-APPLE-OMIT-YEAR=1604:1604-02-29") && now.contains("X-KEEP:this"), "{now}");
    // The 3.0 card beside it was not touched.
    assert_eq!(s.dav("GET", &format!("{BOOK}a.vcf"), &[], "").await.body, CARD);
}

#[tokio::test]
async fn an_account_can_mark_its_own_contact() {
    let s = server();
    s.dav("PUT", &format!("{BOOK}a.vcf"), &[], CARD).await;
    let cookie = s.login().await;
    let session = || async { s.api("GET", "/api/session", &cookie, Value::Null).await.json() };
    assert!(session().await["user"]["me"].is_null());
    let book = session().await["books"][0]["id"].as_i64().unwrap();
    let id = s.api("GET", &format!("/api/books/{book}/contacts"), &cookie, Value::Null).await.json()["contacts"][0]["id"].as_i64().unwrap();
    assert_eq!(s.api("PUT", "/api/account/me", &cookie, json!({ "contactId": id })).await.status, StatusCode::OK);
    let me = session().await["user"]["me"].clone();
    assert_eq!((me["id"].as_i64(), me["name"].as_str()), (Some(id), Some("Ada Lovelace")));
    // The contact itself is as the phone wrote it, and signing in is unchanged.
    assert_eq!(s.dav("GET", &format!("{BOOK}a.vcf"), &[], "").await.body, CARD);
    assert_eq!(session().await["user"]["username"], json!("ada"));
    s.login().await;
    // A contact that is not this account's cannot be chosen.
    assert_eq!(s.api("PUT", "/api/account/me", &cookie, json!({ "contactId": 999_999 })).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.api("PUT", "/api/account/me", &cookie, json!({ "contactId": null })).await.status, StatusCode::OK);
    assert!(session().await["user"]["me"].is_null());
}

#[tokio::test]
async fn an_administrator_manages_other_accounts() {
    let s = server();
    let cookie = s.login().await;
    let list = || async { s.api("GET", "/api/users", &cookie, Value::Null).await.json() };
    let before = list().await;
    assert_eq!(before["users"].as_array().unwrap().len(), 2);
    let me = before["you"].as_i64().unwrap();

    // Adding needs the administrator's own password again.
    let new = json!({ "username": "Cy", "password": "a long enough one", "confirm": "not my password" });
    assert_eq!(s.api("POST", "/api/users", &cookie, new).await.status, StatusCode::FORBIDDEN);
    let new = json!({ "username": "Cy", "password": "short", "confirm": PASSWORD });
    assert_eq!(s.api("POST", "/api/users", &cookie, new).await.status, StatusCode::BAD_REQUEST);
    let new = json!({ "username": "Cy", "password": "a long enough one", "confirm": PASSWORD });
    let cy = s.api("POST", "/api/users", &cookie, new).await.json()["id"].as_i64().unwrap();
    let sign_in = |password: &'static str| s.api("POST", "/api/login", "", json!({ "username": "cy", "password": password }));
    let cy_cookie = {
        let r = sign_in("a long enough one").await;
        assert_eq!(r.status, StatusCode::OK);
        r.headers[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string()
    };

    // The new account is not an administrator and sees none of this.
    assert_eq!(s.api("GET", "/api/users", &cy_cookie, Value::Null).await.status, StatusCode::FORBIDDEN);
    assert_eq!(s.api("GET", "/api/server", &cy_cookie, Value::Null).await.status, StatusCode::FORBIDDEN);

    // A new password signs the account out and replaces the old one.
    let reset = json!({ "password": "another long one", "confirm": PASSWORD });
    assert_eq!(s.api("POST", &format!("/api/users/{cy}/password"), &cookie, reset).await.status, StatusCode::OK);
    assert_eq!(s.api("GET", "/api/session", &cy_cookie, Value::Null).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(sign_in("a long enough one").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(sign_in("another long one").await.status, StatusCode::OK);

    // An administrator's own account is not managed here, and deleting
    // another needs its name typed and the password.
    let own = json!({ "username": "ada", "confirm": PASSWORD });
    assert_eq!(s.api("DELETE", &format!("/api/users/{me}"), &cookie, own).await.status, StatusCode::BAD_REQUEST);
    let wrong = json!({ "username": "someone", "confirm": PASSWORD });
    assert_eq!(s.api("DELETE", &format!("/api/users/{cy}"), &cookie, wrong).await.status, StatusCode::BAD_REQUEST);
    let right = json!({ "username": "cy", "confirm": PASSWORD });
    let gone = s.api("DELETE", &format!("/api/users/{cy}"), &cookie, right).await;
    assert_eq!(gone.status, StatusCode::OK, "{}", gone.body);
    assert!(gone.json()["backup"].as_str().unwrap().contains("before-account-delete"));
    assert_eq!(list().await["users"].as_array().unwrap().len(), 2);
    assert_eq!(sign_in("another long one").await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn conditional_get_paged_sync_and_move() {
    let s = server();
    for n in 1..=5 {
        let card = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u{n}\r\nFN:Person {n}\r\nEND:VCARD\r\n");
        assert_eq!(s.dav("PUT", &format!("{BOOK}{n}.vcf"), &[], &card).await.status, StatusCode::CREATED);
    }
    // A client that already has this version is told so.
    let got = s.dav("GET", &format!("{BOOK}1.vcf"), &[], "").await;
    let again = s.dav("GET", &format!("{BOOK}1.vcf"), &[("If-None-Match", &got.etag())], "").await;
    assert_eq!((again.status, again.body.as_str()), (StatusCode::NOT_MODIFIED, ""));
    assert_eq!(s.dav("GET", &format!("{BOOK}1.vcf"), &[("If-None-Match", "\"other\"")], "").await.status, StatusCode::OK);

    // Sync two at a time until nothing is left; every contact arrives once.
    let ask = |token: String| {
        format!(r#"<sync-collection xmlns="DAV:"><sync-token>{token}</sync-token><sync-level>1</sync-level><limit><nresults>2</nresults></limit><prop><getetag/></prop></sync-collection>"#)
    };
    let token_in = |body: &str| body.split("<D:sync-token>").nth(1).unwrap().split('<').next().unwrap().to_string();
    let (mut token, mut seen, mut rounds) = (String::new(), Vec::new(), 0);
    loop {
        let r = s.dav("REPORT", BOOK, &[], &ask(token.clone())).await;
        assert_eq!(r.status.as_u16(), 207, "{}", r.body);
        seen.extend((1..=5).filter(|n| r.body.contains(&format!("{n}.vcf"))));
        token = token_in(&r.body);
        rounds += 1;
        if !r.body.contains("507 Insufficient Storage") {
            break;
        }
        assert!(r.body.contains("number-of-matches-within-limits") && rounds < 10);
    }
    assert_eq!((seen, rounds), (vec![1, 2, 3, 4, 5], 3));

    // MOVE renames; the old address is reported as gone, the new one as changed.
    let dest = format!("http://localhost{BOOK}moved.vcf");
    assert_eq!(s.dav("MOVE", &format!("{BOOK}1.vcf"), &[("Destination", &dest)], "").await.status, StatusCode::CREATED);
    assert_eq!(s.dav("GET", &format!("{BOOK}1.vcf"), &[], "").await.status, StatusCode::NOT_FOUND);
    assert!(s.dav("GET", &format!("{BOOK}moved.vcf"), &[], "").await.body.contains("Person 1"));
    let delta = s.dav("REPORT", BOOK, &[], &ask(token).replace("<limit><nresults>2</nresults></limit>", "")).await.body;
    assert!(delta.contains("moved.vcf") && delta.contains("1.vcf</D:href><D:status>HTTP/1.1 404"), "{delta}");
    // Onto an existing name only when overwriting is allowed; never onto
    // another account; and a copy beside its original is refused.
    let onto = format!("{BOOK}2.vcf");
    assert_eq!(s.dav("MOVE", &format!("{BOOK}3.vcf"), &[("Destination", &onto), ("Overwrite", "F")], "").await.status, StatusCode::PRECONDITION_FAILED);
    assert_eq!(s.dav("MOVE", &format!("{BOOK}3.vcf"), &[("Destination", "/dav/addressbooks/bob/contacts/x.vcf")], "").await.status, StatusCode::FORBIDDEN);
    assert_eq!(s.dav("COPY", &format!("{BOOK}3.vcf"), &[("Destination", &format!("{BOOK}copy.vcf"))], "").await.status, StatusCode::CONFLICT);
    assert!(s.dav("GET", &format!("{BOOK}3.vcf"), &[], "").await.body.contains("Person 3"));
}

// ------------------------------------------------------------ calendars

const CAL: &str = "/dav/calendars/ada/calendar/";

fn event(uid: &str, summary: &str, lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Phone//EN\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20260101T000000Z\r\n{lines}SUMMARY:{summary}\r\nX-PHONE-ONLY;ODD=\"a;b\":keep me, exactly\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
}

#[tokio::test]
async fn calendar_discovery_the_way_davx5_does_it() {
    let s = server();
    let r = s.dav("PROPFIND", "/.well-known/caldav", &[], "").await;
    assert_eq!((r.status, r.headers[header::LOCATION].to_str().unwrap()), (StatusCode::MOVED_PERMANENTLY, "/dav/"));
    let r = s.dav("OPTIONS", "/dav/", &[], "").await;
    assert!(r.headers["dav"].to_str().unwrap().contains("calendar-access"));

    // Who am I, and where are my calendars?
    let ask = r#"<propfind xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><prop><current-user-principal/><C:calendar-home-set/></prop></propfind>"#;
    let r = s.dav("PROPFIND", "/dav/principals/ada/", &[("Depth", "0")], ask).await;
    assert!(r.body.contains("<CAL:calendar-home-set><D:href>/dav/calendars/ada/</D:href>"), "{}", r.body);

    // What is in there, and what may it hold?
    let ask = r#"<propfind xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:A="http://apple.com/ns/ical/" xmlns:CS="http://calendarserver.org/ns/">
        <prop><resourcetype/><displayname/><A:calendar-color/><C:supported-calendar-component-set/><current-user-privilege-set/><CS:getctag/><sync-token/><C:source/></prop></propfind>"#;
    let r = s.dav("PROPFIND", "/dav/calendars/ada/", &[("Depth", "1")], ask).await;
    assert_eq!(r.status.as_u16(), 207);
    assert!(r.body.contains("<D:href>/dav/calendars/ada/calendar/</D:href>") && r.body.contains("<CAL:calendar/>"), "{}", r.body);
    assert!(r.body.contains("<CAL:comp name=\"VEVENT\"/>") && !r.body.contains("VTODO"), "events only: {}", r.body);
    assert!(r.body.contains("<D:write-content/>") && r.body.contains("urn:x-davit:sync:"));
    // No colour yet, and an unknown property: both "not found", not an error.
    assert!(r.body.contains("404 Not Found") && r.body.contains("calendar-color"));

    // Another account's calendars are out of reach, and an address book is not a calendar.
    assert_eq!(s.dav("PROPFIND", "/dav/calendars/bob/", &[], "").await.status, StatusCode::FORBIDDEN);
    assert_eq!(s.dav("PROPFIND", "/dav/calendars/ada/contacts/", &[], "").await.status, StatusCode::NOT_FOUND);
    // Signing in is the same as for contacts: no password, no answer.
    let req = Request::builder().method("PROPFIND").uri(CAL).body(Body::empty()).unwrap();
    assert_eq!(s.send(req).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn events_upload_download_and_conditions() {
    let s = server();
    let lunch = event("ev-1", "Lunch", "DTSTART;TZID=Europe/Berlin:20260314T120000\r\nDTEND;TZID=Europe/Berlin:20260314T130000\r\n");
    let r = s.dav("PUT", &format!("{CAL}ev-1.ics"), &[("If-None-Match", "*"), ("Content-Type", "text/calendar")], &lunch).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    let etag = r.etag();
    // Exactly what was sent comes back, so the phone's copy stays current.
    let got = s.dav("GET", &format!("{CAL}ev-1.ics"), &[], "").await;
    assert_eq!((got.body.as_str(), got.etag()), (lunch.as_str(), etag.clone()));
    assert!(got.headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/calendar"));
    assert_eq!(s.dav("GET", &format!("{CAL}ev-1.ics"), &[("If-None-Match", &etag)], "").await.status, StatusCode::NOT_MODIFIED);

    // Creating over it, or changing it from a stale copy, is refused.
    assert_eq!(s.dav("PUT", &format!("{CAL}ev-1.ics"), &[("If-None-Match", "*")], &lunch).await.status, StatusCode::PRECONDITION_FAILED);
    let later = lunch.replace("T120000", "T123000");
    assert_eq!(s.dav("PUT", &format!("{CAL}ev-1.ics"), &[("If-Match", "\"stale\"")], &later).await.status, StatusCode::PRECONDITION_FAILED);
    let r = s.dav("PUT", &format!("{CAL}ev-1.ics"), &[("If-Match", &etag)], &later).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_ne!(r.etag(), etag);

    // The same event under a second name, a task, and junk are all refused,
    // each with the reason clients look for; nothing of them is stored.
    let r = s.dav("PUT", &format!("{CAL}copy.ics"), &[], &lunch).await;
    assert!(r.status == StatusCode::CONFLICT && r.body.contains("no-uid-conflict") && r.body.contains("ev-1.ics"), "{}", r.body);
    let task = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:Buy milk\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    let r = s.dav("PUT", &format!("{CAL}task.ics"), &[], task).await;
    assert!(r.status == StatusCode::FORBIDDEN && r.body.contains("valid-calendar-object-resource"), "{}", r.body);
    let r = s.dav("PUT", &format!("{CAL}junk.ics"), &[], "not a calendar").await;
    assert!(r.status == StatusCode::FORBIDDEN && r.body.contains("valid-calendar-data"), "{}", r.body);
    let listing = s.dav("PROPFIND", CAL, &[("Depth", "1")], "").await.body;
    assert!(listing.contains("ev-1.ics") && !listing.contains("copy.ics") && !listing.contains("task.ics") && !listing.contains("junk.ics"));

    // Deleting needs the current version too, and then it is gone.
    assert_eq!(s.dav("DELETE", &format!("{CAL}ev-1.ics"), &[("If-Match", &etag)], "").await.status, StatusCode::PRECONDITION_FAILED);
    assert_eq!(s.dav("DELETE", &format!("{CAL}ev-1.ics"), &[], "").await.status, StatusCode::NO_CONTENT);
    assert_eq!(s.dav("GET", &format!("{CAL}ev-1.ics"), &[], "").await.status, StatusCode::NOT_FOUND);
    // Contacts were not touched by any of this.
    assert_eq!(s.dav("PROPFIND", BOOK, &[("Depth", "1")], "").await.status.as_u16(), 207);
}

#[tokio::test]
async fn calendar_sync_multiget_and_period_queries() {
    let s = server();
    let server = &s;
    let put = |name: &'static str, text: String| async move { server.dav("PUT", &format!("{CAL}{name}"), &[], &text).await.status };
    assert_eq!(put("march.ics", event("m", "March", "DTSTART:20260314T120000Z\r\nDTEND:20260314T130000Z\r\n")).await, StatusCode::CREATED);
    assert_eq!(put("june.ics", event("j", "June", "DTSTART:20260614T120000Z\r\nDTEND:20260614T130000Z\r\n")).await, StatusCode::CREATED);
    assert_eq!(put("weekly.ics", event("w", "Weekly", "DTSTART;TZID=Europe/Berlin:20260105T100000\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY;UNTIL=20260430T000000Z\r\n")).await, StatusCode::CREATED);
    assert_eq!(put("birthday.ics", event("b", "Birthday", "DTSTART;VALUE=DATE:20200615\r\nRRULE:FREQ=YEARLY\r\n")).await, StatusCode::CREATED);

    // First sync: everything, and a token.
    let sync = |token: String| format!(r#"<sync-collection xmlns="DAV:"><sync-token>{token}</sync-token><sync-level>1</sync-level><prop><getetag/></prop></sync-collection>"#);
    let token_in = |body: &str| body.split("<D:sync-token>").nth(1).unwrap().split('<').next().unwrap().to_string();
    let first = s.dav("REPORT", CAL, &[], &sync(String::new())).await;
    assert_eq!(first.body.matches("<D:response>").count(), 4, "{}", first.body);
    let token = token_in(&first.body);
    // A contacts token is not a calendar token, even with the right numbers.
    let wrong = token.replace(":c", ":");
    assert!(s.dav("REPORT", CAL, &[], &sync(wrong)).await.body.contains("valid-sync-token"));

    // One changed, one deleted: the next sync says exactly that.
    s.dav("PUT", &format!("{CAL}march.ics"), &[], &event("m", "March, moved", "DTSTART:20260315T120000Z\r\nDTEND:20260315T130000Z\r\n")).await;
    s.dav("DELETE", &format!("{CAL}june.ics"), &[], "").await;
    let delta = s.dav("REPORT", CAL, &[], &sync(token)).await.body;
    assert!(delta.contains("march.ics") && delta.contains("june.ics</D:href><D:status>HTTP/1.1 404") && !delta.contains("weekly.ics"), "{delta}");

    // Fetching several at once, with their text; one that is gone says so.
    let get = format!(
        r#"<C:calendar-multiget xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><prop><getetag/><C:calendar-data/></prop>
           <href>{CAL}march.ics</href><href>http://localhost{CAL}weekly.ics</href><href>{CAL}june.ics</href><href>/dav/calendars/bob/calendar/x.ics</href></C:calendar-multiget>"#
    );
    let r = s.dav("REPORT", CAL, &[], &get).await.body;
    assert!(r.contains("SUMMARY:March\\, moved") || r.contains("SUMMARY:March, moved"), "{r}");
    assert!(r.contains("RRULE:FREQ=WEEKLY") && r.contains("keep me, exactly") && r.matches("404 Not Found").count() == 2, "{r}");

    // "Events of this period", as DAVx5 asks when it limits how far back it syncs.
    let period = |start: &str, end: &str| {
        format!(
            r#"<C:calendar-query xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><prop><getetag/></prop><C:filter><C:comp-filter name="VCALENDAR">
               <C:comp-filter name="VEVENT"><C:time-range start="{start}" end="{end}"/></C:comp-filter></C:comp-filter></C:filter></C:calendar-query>"#
        )
    };
    let found = |body: &str| ["march", "weekly", "birthday", "june"].iter().filter(|n| body.contains(&format!("{n}.ics"))).copied().collect::<Vec<_>>();
    let r = s.dav("REPORT", CAL, &[], &period("20260310T000000Z", "20260320T000000Z")).await.body;
    assert_eq!(found(&r), vec!["march", "weekly"], "{r}");
    // The weekly series ended in April; the birthday comes round every June.
    let r = s.dav("REPORT", CAL, &[], &period("20260601T000000Z", "20260701T000000Z")).await.body;
    assert_eq!(found(&r), vec!["birthday"], "{r}");
    let r = s.dav("REPORT", CAL, &[], &period("20270610T000000Z", "20270620T000000Z")).await.body;
    assert_eq!(found(&r), vec!["birthday"], "{r}");
    // Between two Mondays of the series, nothing.
    let r = s.dav("REPORT", CAL, &[], &period("20260107T000000Z", "20260110T000000Z")).await.body;
    assert_eq!(found(&r), Vec::<&str>::new(), "{r}");
    // Asking for tasks finds none; asking for everything finds all three.
    let tasks = period("20260101T000000Z", "20270101T000000Z").replace("VEVENT", "VTODO");
    assert_eq!(s.dav("REPORT", CAL, &[], &tasks).await.body.matches("<D:response>").count(), 0);
    let all = r#"<C:calendar-query xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><prop><getetag/></prop><C:filter><C:comp-filter name="VCALENDAR"/></C:filter></C:calendar-query>"#;
    assert_eq!(s.dav("REPORT", CAL, &[], all).await.body.matches("<D:response>").count(), 3);
}

#[tokio::test]
async fn calendars_are_created_changed_and_deleted_by_a_client() {
    let s = server();
    let make = r#"<C:mkcalendar xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:A="http://apple.com/ns/ical/"><set><prop>
        <displayname>Work &amp; travel</displayname><A:calendar-color>#0F766EFF</A:calendar-color>
        <C:supported-calendar-component-set><C:comp name="VEVENT"/></C:supported-calendar-component-set></prop></set></C:mkcalendar>"#;
    assert_eq!(s.dav("MKCALENDAR", "/dav/calendars/ada/work/", &[], make).await.status, StatusCode::CREATED);
    assert_eq!(s.dav("MKCALENDAR", "/dav/calendars/ada/work/", &[], make).await.status, StatusCode::METHOD_NOT_ALLOWED);
    let r = s.dav("PROPFIND", "/dav/calendars/ada/work/", &[("Depth", "0")], "").await.body;
    assert!(r.contains("Work &amp; travel") && r.contains("#0F766EFF"), "{r}");
    // A list for tasks only is declined, and so is a calendar outside the account.
    let tasks = make.replace("VEVENT", "VTODO");
    assert_eq!(s.dav("MKCALENDAR", "/dav/calendars/ada/todo/", &[], &tasks).await.status, StatusCode::FORBIDDEN);
    assert_eq!(s.dav("MKCALENDAR", "/dav/calendars/bob/mine/", &[], make).await.status, StatusCode::FORBIDDEN);

    // Rename and recolour; a colour that is not one changes nothing at all.
    let patch = |color: &str| {
        format!(r#"<propertyupdate xmlns="DAV:" xmlns:A="http://apple.com/ns/ical/"><set><prop><displayname>Office</displayname><A:calendar-color>{color}</A:calendar-color></prop></set></propertyupdate>"#)
    };
    let r = s.dav("PROPPATCH", "/dav/calendars/ada/work/", &[], &patch("purple")).await.body;
    assert!(r.contains("403 Forbidden") && r.contains("424 Failed Dependency"), "{r}");
    assert!(s.dav("PROPFIND", "/dav/calendars/ada/work/", &[("Depth", "0")], "").await.body.contains("Work &amp; travel"));
    let r = s.dav("PROPPATCH", "/dav/calendars/ada/work/", &[], &patch("#AA3355")).await.body;
    assert!(r.contains("200 OK") && !r.contains("403"), "{r}");
    let r = s.dav("PROPFIND", "/dav/calendars/ada/work/", &[("Depth", "0")], "").await.body;
    assert!(r.contains(">Office<") && r.contains("#AA3355"), "{r}");

    // A calendar with an event, or with one in its trash, is not deleted.
    let ev = event("e", "Trip", "DTSTART:20260314T120000Z\r\n");
    s.dav("PUT", "/dav/calendars/ada/work/e.ics", &[], &ev).await;
    assert_eq!(s.dav("DELETE", "/dav/calendars/ada/work/", &[], "").await.status, StatusCode::FORBIDDEN);
    s.dav("DELETE", "/dav/calendars/ada/work/e.ics", &[], "").await;
    assert_eq!(s.dav("DELETE", "/dav/calendars/ada/work/", &[], "").await.status, StatusCode::FORBIDDEN, "its trash holds the event");
    let trashed: i64 = s.state.db.lock().query_row("SELECT COUNT(*) FROM event_trash", [], |r| r.get(0)).unwrap();
    assert_eq!(trashed, 1, "a deleted event waits in the trash");
}


#[tokio::test]
async fn the_web_calendar_api() {
    let s = server();
    let cookie = s.login().await;
    let tz = "America/New_York";
    let cals = s.api("GET", "/api/calendars", &cookie, Value::Null).await.json();
    let cal = cals["calendars"][0]["id"].as_i64().unwrap();
    let week = |from: &str, to: &str| format!("/api/events?from={from}&to={to}&tz={tz}");
    let titles = |v: &Value| v["events"].as_array().unwrap().iter().map(|e| format!("{} {}", e["start"].as_str().unwrap(), e["title"].as_str().unwrap())).collect::<Vec<_>>();

    // A weekly stand-up made in the web calendar.
    let form = json!({ "title": "Stand-up", "start": "2026-03-02T10:00", "end": "2026-03-02T10:30", "timezone": tz, "busy": true, "status": "confirmed",
        "reminders": [10], "repeat": { "freq": "weekly", "interval": 1, "ends": "never" } });
    let made = s.api("POST", &format!("/api/calendars/{cal}/events"), &cookie, json!({ "tz": tz, "event": form })).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let id = made.json()["id"].as_i64().unwrap();
    // It syncs to the phone like any other event.
    let listing = s.dav("PROPFIND", CAL, &[("Depth", "1")], "").await.body;
    assert!(listing.contains(".ics"), "{listing}");

    let three = s.api("GET", &week("2026-03-01", "2026-03-22"), &cookie, Value::Null).await.json();
    assert_eq!(titles(&three), vec!["2026-03-02T10:00 Stand-up", "2026-03-09T10:00 Stand-up", "2026-03-16T10:00 Stand-up"]);
    let second = three["events"][1].clone();
    assert!(second["repeats"].as_bool().unwrap() && second["at"].is_string());

    // Only the 9th moves; then from the 16th on it is called something else.
    let open = s.api("GET", &format!("/api/events/{id}?at={}&tz={tz}", second["at"].as_str().unwrap()), &cookie, Value::Null).await.json();
    let mut one = open["event"].clone();
    assert_eq!(one["start"], json!("2026-03-09T10:00"));
    one["start"] = json!("2026-03-09T14:00");
    one["end"] = json!("2026-03-09T14:30");
    let r = s.api("PUT", &format!("/api/events/{id}"), &cookie, json!({ "etag": open["etag"], "tz": tz, "scope": "one", "at": second["at"], "event": one })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    // The page's copy is now out of date: saving it again is refused.
    let stale = s.api("PUT", &format!("/api/events/{id}"), &cookie, json!({ "etag": open["etag"], "tz": tz, "event": open["event"] })).await;
    assert!(stale.status == StatusCode::CONFLICT && stale.json()["conflict"] == json!(true));

    let third_at = three["events"][2]["at"].as_str().unwrap().to_string();
    let open = s.api("GET", &format!("/api/events/{id}?at={third_at}&tz={tz}"), &cookie, Value::Null).await.json();
    let mut rest = open["event"].clone();
    rest["title"] = json!("Team sync");
    let r = s.api("PUT", &format!("/api/events/{id}"), &cookie, json!({ "etag": open["etag"], "tz": tz, "scope": "following", "at": third_at, "event": rest })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let after = s.api("GET", &week("2026-03-01", "2026-03-31"), &cookie, Value::Null).await.json();
    assert_eq!(titles(&after), vec!["2026-03-02T10:00 Stand-up", "2026-03-09T14:00 Stand-up", "2026-03-16T10:00 Team sync", "2026-03-23T10:00 Team sync", "2026-03-30T10:00 Team sync"]);

    // Changing all of the first series from one occurrence keeps its first date.
    let at = after["events"][0]["at"].as_str().unwrap().to_string();
    let open = s.api("GET", &format!("/api/events/{id}?at={at}&tz={tz}"), &cookie, Value::Null).await.json();
    let mut all = open["event"].clone();
    all["location"] = json!("Room 4");
    let r = s.api("PUT", &format!("/api/events/{id}"), &cookie, json!({ "etag": open["etag"], "tz": tz, "scope": "all", "at": at, "event": all })).await;
    assert_eq!(r.status, StatusCode::OK);
    let firsts = s.api("GET", &week("2026-03-01", "2026-03-08"), &cookie, Value::Null).await.json();
    assert_eq!((firsts["events"][0]["start"].as_str(), firsts["events"][0]["location"].as_str()), (Some("2026-03-02T10:00"), Some("Room 4")));

    // Deleting one occurrence, then the whole team series (to the trash).
    let team = after["events"][3].clone();
    let open = s.api("GET", &format!("/api/events/{}", team["id"]), &cookie, Value::Null).await.json();
    let r = s.api("POST", &format!("/api/events/{}/delete", team["id"]), &cookie, json!({ "etag": open["etag"], "tz": tz, "scope": "one", "at": team["at"] })).await.json();
    assert_eq!(r["deleted"], json!(false));
    let r = s.api("POST", &format!("/api/events/{}/delete", team["id"]), &cookie, json!({ "tz": tz, "scope": "all" })).await.json();
    assert_eq!(r["deleted"], json!(true));
    let trash = s.api("GET", &format!("/api/calendars/{cal}/trash"), &cookie, Value::Null).await.json();
    assert_eq!(trash["items"][0]["summary"], json!("Team sync"));
    let r = s.api("POST", &format!("/api/calendars/{cal}/trash/restore"), &cookie, json!({ "ids": [trash["items"][0]["id"]] })).await.json();
    assert_eq!(r["restored"], json!(1));
    let back = s.api("GET", &week("2026-03-15", "2026-03-31"), &cookie, Value::Null).await.json();
    assert_eq!(titles(&back), vec!["2026-03-16T10:00 Team sync", "2026-03-30T10:00 Team sync"], "back, still without the 23rd");

    // Another account sees none of it.
    s.api("POST", "/api/users", &cookie, json!({ "username": "cy", "password": "a long enough one", "confirm": PASSWORD })).await;
    let r = s.api("POST", "/api/login", "", json!({ "username": "cy", "password": "a long enough one" })).await;
    let cy = r.headers[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(s.api("GET", &format!("/api/events/{id}"), &cy, Value::Null).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.api("GET", &week("2026-03-01", "2026-03-31"), &cy, Value::Null).await.json()["events"], json!([]));
    assert_eq!(s.api("POST", &format!("/api/calendars/{cal}/events"), &cy, json!({ "event": form })).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn calendar_import_export_and_birthdays() {
    let s = server();
    let cookie = s.login().await;
    let cal = s.api("GET", "/api/calendars", &cookie, Value::Null).await.json()["calendars"][0]["id"].as_i64().unwrap();
    let file = "BEGIN:VCALENDAR\r\nPRODID:-//Google Inc//Google Calendar 70.9054//EN\r\nVERSION:2.0\r\nMETHOD:PUBLISH\r\nX-WR-CALNAME:Me\r\n\
        BEGIN:VEVENT\r\nDTSTART:20260314T120000Z\r\nDTEND:20260314T130000Z\r\nUID:a@google.com\r\nSUMMARY:Lunch\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20260320\r\nUID:b@google.com\r\nSUMMARY:Holiday\r\nEND:VEVENT\r\n\
        BEGIN:VTODO\r\nUID:t\r\nSUMMARY:Task\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    let import = |body: &'static str| {
        let req = Request::builder().method("POST").uri(format!("/api/calendars/{cal}/import")).header(header::COOKIE, &cookie).header("x-davit", "1").body(Body::from(body)).unwrap();
        s.send(req)
    };
    let r = import(file).await.json();
    assert_eq!((r["created"].as_i64(), r["skipped"].as_i64(), r["failedCount"].as_i64()), (Some(2), Some(1), Some(0)), "{r}");
    let r = import(file).await.json();
    assert_eq!((r["created"].as_i64(), r["unchanged"].as_i64()), (Some(0), Some(2)), "importing again duplicates nothing: {r}");

    let out = s.api("GET", &format!("/api/calendars/{cal}/export"), &cookie, Value::Null).await;
    assert!(out.headers[header::CONTENT_TYPE].to_str().unwrap().starts_with("text/calendar"));
    assert!(out.body.contains("SUMMARY:Lunch") && out.body.contains("SUMMARY:Holiday") && !out.body.contains("VTODO") && !out.body.contains("METHOD"));

    // Birthdays come from the contacts.
    let card = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:bd\r\nFN:Ada Lovelace\r\nBDAY:1990-12-10\r\nEND:VCARD\r\n";
    s.dav("PUT", &format!("{BOOK}bd.vcf"), &[], card).await;
    let r = s.api("GET", "/api/events?from=2026-12-01&to=2027-01-01&tz=UTC", &cookie, Value::Null).await.json();
    assert_eq!(r["dates"][0]["name"], json!("Ada Lovelace"));
    assert_eq!((r["dates"][0]["date"].as_str(), r["dates"][0]["years"].as_i64(), r["dates"][0]["kind"].as_str()), (Some("2026-12-10"), Some(36), Some("birthday")));
    assert_eq!(s.api("GET", "/api/events?from=2026-01-01&to=2028-01-01", &cookie, Value::Null).await.status, StatusCode::BAD_REQUEST, "at most 400 days");

    // Calendars are added, renamed and removed; a full one stays.
    let r = s.api("POST", "/api/calendars", &cookie, json!({ "name": "Work", "color": "#AA3355" })).await.json();
    let work = r["id"].as_i64().unwrap();
    assert_eq!(s.api("POST", "/api/calendars", &cookie, json!({ "name": "Bad", "color": "pink" })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(s.api("PUT", &format!("/api/calendars/{work}"), &cookie, json!({ "name": "Office" })).await.status, StatusCode::OK);
    assert_eq!(s.api("DELETE", &format!("/api/calendars/{cal}"), &cookie, Value::Null).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(s.api("DELETE", &format!("/api/calendars/{work}"), &cookie, Value::Null).await.status, StatusCode::OK);
}

#[tokio::test]
async fn birthdays_sync_as_a_read_only_calendar() {
    const BDAYS: &str = "/dav/calendars/ada/contact-birthdays/";
    let s = server();
    let cookie = s.login().await;
    let grace = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g\r\nFN:Grace Hopper\r\nBDAY:1906-12-09\r\nEND:VCARD\r\n";
    assert_eq!(s.dav("PUT", &format!("{BOOK}g.vcf"), &[], grace).await.status, StatusCode::CREATED);
    let ask = r#"<propfind xmlns="DAV:" xmlns:CS="http://calendarserver.org/ns/"><prop><displayname/><current-user-privilege-set/><CS:getctag/><sync-token/><supported-report-set/></prop></propfind>"#;

    // Off until asked for: a phone does not gain a calendar by itself.
    assert!(!s.dav("PROPFIND", "/dav/calendars/ada/", &[("Depth", "1")], ask).await.body.contains("Birthdays"));
    assert_eq!(s.dav("PROPFIND", BDAYS, &[], ask).await.status, StatusCode::NOT_FOUND);
    let set = |v: Value| s.api("PUT", "/api/account", &cookie, json!({ "settings": v }));
    assert_eq!(set(json!({ "birthdayCalendar": true })).await.status, StatusCode::OK);
    let home = s.dav("PROPFIND", "/dav/calendars/ada/", &[("Depth", "1")], ask).await.body;
    assert!(home.contains("<D:displayname>Birthdays</D:displayname>") && home.contains("<D:displayname>Calendar</D:displayname>"), "{home}");

    // Read-only, and no promise of incremental sync it could not keep.
    let ctag = |body: &str| body.split("<CS:getctag>").nth(1).unwrap().split('<').next().unwrap().to_string();
    let before = s.dav("PROPFIND", BDAYS, &[("Depth", "0")], ask).await.body;
    assert!(before.contains("<D:read/>") && !before.contains("<D:write"), "{before}");
    assert!(before.contains("calendar-query") && !before.contains("sync-collection") && !before.contains("urn:x-davit:sync:"), "{before}");
    let sync = r#"<sync-collection xmlns="DAV:"><sync-token/><prop><getetag/></prop></sync-collection>"#;
    assert_eq!(s.dav("REPORT", BDAYS, &[], sync).await.status, StatusCode::FORBIDDEN);

    // What DAVx5 does next: which events (of now on), then fetch them.
    let query = r#"<C:calendar-query xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><prop><getetag/></prop><C:filter><C:comp-filter name="VCALENDAR"><C:comp-filter name="VEVENT"><C:time-range start="20260901T000000Z"/></C:comp-filter></C:comp-filter></C:filter></C:calendar-query>"#;
    let listed = s.dav("REPORT", BDAYS, &[("Depth", "1")], query).await.body;
    let href = listed.split("<D:href>").nth(1).unwrap().split('<').next().unwrap().to_string();
    let multiget = format!(r#"<C:calendar-multiget xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><prop><getetag/><C:calendar-data/></prop><href>{href}</href></C:calendar-multiget>"#);
    let got = s.dav("REPORT", BDAYS, &[], &multiget).await.body;
    assert!(got.contains("SUMMARY:Grace Hopper's birthday (1906)"), "{got}");
    assert!(got.contains("RRULE:FREQ=YEARLY") && got.contains("TRIGGER:PT540M"), "reminds at 9:00: {got}");
    let one = s.dav("GET", &href, &[], "").await;
    assert_eq!((one.status, one.body.matches("BEGIN:VALARM").count()), (StatusCode::OK, 1));
    assert_eq!(s.dav("GET", &href, &[("If-None-Match", &one.etag())], "").await.status, StatusCode::NOT_MODIFIED);

    // Nothing can be written to it, and the contact is not touched by trying.
    let lunch = event("ev-1", "Lunch", "DTSTART:20260314T120000Z\r\n");
    for (method, path) in [("PUT", format!("{BDAYS}x.ics")), ("PUT", href.clone()), ("DELETE", href.clone()), ("DELETE", BDAYS.into()), ("PROPPATCH", BDAYS.into()), ("MKCALENDAR", BDAYS.into())] {
        let r = s.dav(method, &path, &[], &lunch).await;
        assert!(r.status == StatusCode::FORBIDDEN && r.body.contains("need-privileges"), "{method} {path}: {} {}", r.status, r.body);
    }
    assert_eq!(s.dav("GET", &format!("{BOOK}g.vcf"), &[], "").await.body, grace);

    // The tag stays while nothing changes, and moves with a reminder setting
    // or a contact; the event keeps its address.
    assert_eq!(ctag(&s.dav("PROPFIND", BDAYS, &[("Depth", "0")], ask).await.body), ctag(&before));
    assert_eq!(set(json!({ "birthdayCalendar": true, "birthdayTime": "08:00", "birthdayAhead": 7 })).await.status, StatusCode::OK);
    let sooner = s.dav("GET", &href, &[], "").await;
    assert!(sooner.body.contains("TRIGGER:PT480M") && sooner.body.contains("TRIGGER:-PT9600M"), "{}", sooner.body);
    let moved = s.dav("PROPFIND", BDAYS, &[("Depth", "0")], ask).await.body;
    assert_ne!(ctag(&moved), ctag(&before));
    assert_eq!(s.dav("PUT", &format!("{BOOK}g.vcf"), &[], &grace.replace("12-09", "12-10")).await.status, StatusCode::NO_CONTENT);
    assert!(s.dav("GET", &href, &[], "").await.body.contains("DTSTART;VALUE=DATE:19701210"));
    assert_ne!(ctag(&s.dav("PROPFIND", BDAYS, &[("Depth", "0")], ask).await.body), ctag(&moved));
    assert_eq!(set(json!({ "birthdayCalendar": true, "birthdayAlarm": false })).await.status, StatusCode::OK);
    assert!(!s.dav("GET", &href, &[], "").await.body.contains("VALARM"), "no reminder when none is wanted");
    assert_eq!(s.dav("DELETE", &format!("{BOOK}g.vcf"), &[], "").await.status, StatusCode::NO_CONTENT);
    assert_eq!(s.dav("GET", &href, &[], "").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_feed_shows_its_calendars_and_keeps_the_rest_back() {
    let s = server();
    let cookie = s.login().await;
    let get = |path: String| s.send(Request::builder().uri(path).body(Body::empty()).unwrap());
    let soon = (chrono::Utc::now() + chrono::Duration::days(3)).format("%Y%m%d").to_string();
    let meeting = event("guest@example.org", "Dentist", &format!(
        "DTSTART;TZID=Europe/Berlin:{soon}T100000\r\nRRULE:FREQ=WEEKLY\r\nLOCATION:Main St 1\r\nDESCRIPTION:Bring the card\r\nORGANIZER:mailto:boss@example.org\r\nATTENDEE;CN=Grace:mailto:grace@example.org\r\nATTACH:https://example.org/secret\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT5M\r\nDESCRIPTION:Alarmed\r\nEND:VALARM\r\n"));
    // Alarms go after the event's own lines in a real event.
    let meeting = meeting.replace("SUMMARY:Dentist\r\nX-PHONE", "X-PHONE").replace("LOCATION:", "SUMMARY:Dentist\r\nLOCATION:").replace("BEGIN:VEVENT", "BEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT");
    let private = event("p", "Interview", &format!("DTSTART:{soon}T080000Z\r\nCLASS:PRIVATE\r\nLOCATION:Elsewhere\r\n"));
    let off = event("c", "Called off", &format!("DTSTART:{soon}T080000Z\r\nSTATUS:CANCELLED\r\n"));
    let old = event("o", "Long ago", "DTSTART:20150101T080000Z\r\nDTEND:20150101T090000Z\r\n");
    for (name, text) in [("m", &meeting), ("p", &private), ("c", &off), ("o", &old)] {
        let r = s.dav("PUT", &format!("{CAL}{name}.ics"), &[], text).await;
        assert_eq!(r.status, StatusCode::CREATED, "{name}: {}", r.body);
    }
    let work = s.api("POST", "/api/calendars", &cookie, json!({ "name": "Work" })).await.json()["id"].as_i64().unwrap();
    let r = s.dav("PUT", &format!("{BOOK}g.vcf"), &[], "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g\r\nFN:Grace Hopper\r\nBDAY:1906-12-09\r\nEND:VCARD\r\n").await;
    assert_eq!(r.status, StatusCode::CREATED);
    let make = |body: Value| s.api("POST", "/api/feeds", &cookie, body);

    let r = make(json!({ "label": "Homepage", "calendars": null, "birthdays": true })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let path = r.json()["path"].as_str().unwrap().to_string();
    let feed = get(path.clone()).await;
    assert_eq!((feed.status, feed.headers[header::CONTENT_TYPE].to_str().unwrap()), (StatusCode::OK, "text/calendar; charset=utf-8"));
    let body = &feed.body;
    for there in ["SUMMARY:Dentist", "LOCATION:Main St 1", "RRULE:FREQ=WEEKLY", "BEGIN:VTIMEZONE", "SUMMARY:Busy", "SUMMARY:Grace Hopper's birthday (1906)", "X-WR-CALNAME:Homepage"] {
        assert!(body.contains(there), "{there} is missing: {body}");
    }
    for held in ["ATTENDEE", "ORGANIZER", "boss@", "grace@", "VALARM", "ATTACH", "X-PHONE-ONLY", "Interview", "Elsewhere", "Called off", "Long ago"] {
        assert!(!body.contains(held), "{held} got out: {body}");
    }
    assert!(davit::ical::parse(body).is_ok(), "{body}");
    // The stored event is as it was sent.
    assert_eq!(s.dav("GET", &format!("{CAL}m.ics"), &[], "").await.body, meeting);

    // Asked again with its tag, nothing is sent twice.
    let again = s.send(Request::builder().uri(&path).header(header::IF_NONE_MATCH, feed.etag()).body(Body::empty()).unwrap()).await;
    assert_eq!((again.status, again.body.as_str()), (StatusCode::NOT_MODIFIED, ""));

    // Busy only: when, and nothing else; not even an address in the UID.
    let busy = get(make(json!({ "label": "Team", "calendars": null, "birthdays": true, "busyOnly": true })).await.json()["path"].as_str().unwrap().into()).await.body;
    assert_eq!(busy.matches("SUMMARY:Busy").count(), 2, "{busy}");
    for held in ["Dentist", "Main St", "Bring", "guest@", "Grace", "Interview"] {
        assert!(!busy.contains(held), "{held} got out: {busy}");
    }

    // One calendar only: the empty one.
    let one = get(make(json!({ "label": "Work", "calendars": [work] })).await.json()["path"].as_str().unwrap().into()).await;
    assert!(one.status == StatusCode::OK && !one.body.contains("VEVENT"), "{}", one.body);
    // Choosing none, or a calendar that is not one's own, is refused.
    assert_eq!(make(json!({ "label": "None", "calendars": [] })).await.status, StatusCode::BAD_REQUEST);
    let bobs = {
        let conn = s.state.db.lock();
        let bob = db::user_by_name(&conn, "bob").unwrap().unwrap();
        davit::cal::calendars(&conn, bob.id).unwrap()[0].id
    };
    assert_eq!(make(json!({ "label": "Bob's", "calendars": [bobs] })).await.status, StatusCode::NOT_FOUND);

    // The key opens the feed only, and only until it is revoked.
    let key = path.trim_start_matches("/feed/").trim_end_matches(".ics").to_string();
    assert_eq!(s.with_key("/api/dashboard", &key).await.status, StatusCode::UNAUTHORIZED);
    let basic = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("ada:{key}")));
    let r = s.send(Request::builder().method("PROPFIND").uri(CAL).header(header::AUTHORIZATION, basic).body(Body::empty()).unwrap()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "a feed's key is not a sync password");
    let listed = s.api("GET", "/api/feeds", &cookie, Value::Null).await.json();
    assert_eq!(listed["feeds"].as_array().unwrap().len(), 3, "refused feeds leave nothing behind: {listed}");
    assert!(listed["feeds"][0]["lastUsed"].is_i64() && !listed.to_string().contains(&key), "{listed}");
    assert_eq!(s.api("GET", "/api/feeds", "", Value::Null).await.status, StatusCode::UNAUTHORIZED);
    let id = listed["feeds"][0]["id"].as_i64().unwrap();
    assert_eq!(s.api("DELETE", &format!("/api/feeds/{id}"), &cookie, Value::Null).await.status, StatusCode::OK);
    assert_eq!(get(path).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_cancelled_or_declined_occurrence_is_not_shown_as_planned() {
    let s = server();
    let cookie = s.login().await;
    let day = |n: i64| (chrono::Utc::now() + chrono::Duration::days(n)).format("%Y%m%d").to_string();
    let series = event("s", "Class", &format!("DTSTART:{}T100000Z\r\nRRULE:FREQ=DAILY\r\n", day(1)));
    let one = format!("BEGIN:VEVENT\r\nUID:s\r\nDTSTAMP:20260101T000000Z\r\nRECURRENCE-ID:{0}T100000Z\r\nDTSTART:{0}T100000Z\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\nEND:VCALENDAR", day(2));
    let r = s.dav("PUT", &format!("{CAL}s.ics"), &[], &series.replace("END:VCALENDAR", &one)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    // This account's own address, through the contact marked as its owner.
    let me = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:me\r\nFN:Ada\r\nEMAIL:ada@example.com\r\nEND:VCARD\r\n";
    assert_eq!(s.dav("PUT", &format!("{BOOK}me.vcf"), &[], me).await.status, StatusCode::CREATED);
    {
        let conn = s.state.db.lock();
        conn.execute("UPDATE users SET me_uid = 'me' WHERE username = 'ada'", []).unwrap();
    }
    let party = event("d", "Party", &format!("DTSTART:{}T200000Z\r\nORGANIZER:mailto:bob@example.com\r\nATTENDEE;PARTSTAT=DECLINED:mailto:ada@example.com\r\n", day(3)));
    assert_eq!(s.dav("PUT", &format!("{CAL}d.ics"), &[], &party).await.status, StatusCode::CREATED);
    let made = s.api("POST", "/api/feeds", &cookie, json!({ "label": "x", "calendars": null })).await.json();
    let body = s.send(Request::builder().uri(made["path"].as_str().unwrap()).body(Body::empty()).unwrap()).await.body;
    assert!(body.contains("STATUS:CANCELLED") && body.contains(&format!("RECURRENCE-ID:{}T100000Z", day(2))), "{body}");
    assert!(!body.contains("Party"), "{body}");
}

#[tokio::test]
async fn wrong_feed_addresses_lock_out_the_guesser() {
    let s = server();
    let try_one = || s.send(Request::builder().uri("/feed/wrong.ics").body(Body::empty()).unwrap());
    for _ in 0..6 {
        assert_eq!(try_one().await.status, StatusCode::NOT_FOUND);
    }
    assert_eq!(try_one().await.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn subscribed_calendars() {
    let s = server();
    let cookie = s.login().await;
    // Only https, and never an address inside the network.
    for url in ["http://example.com/a.ics", "https://127.0.0.1/a.ics", "webcal://10.0.0.1/a.ics", ""] {
        let r = s.api("POST", "/api/subscriptions", &cookie, json!({ "url": url })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{url}: {}", r.body);
    }
    assert_eq!(s.api("GET", "/api/subscriptions", &cookie, Value::Null).await.json()["subscriptions"], json!([]));

    // A feed as if fetched (the download itself is fenced off in tests).
    let feed = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Family\r\nBEGIN:VEVENT\r\nUID:f1\r\nDTSTART:20261210T180000Z\r\nDTEND:20261210T200000Z\r\nSUMMARY:Recital\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:f2\r\nDTSTART;VALUE=DATE:20261201\r\nRRULE:FREQ=WEEKLY;COUNT=4\r\nSUMMARY:Bins out\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let sub = {
        let conn = s.state.db.lock();
        let user = davit::db::user_by_name(&conn, "ada").unwrap().unwrap().id;
        conn.execute("INSERT INTO subscriptions(user_id, name, url, color, created) VALUES (?1, 'Family', 'https://example.com/secret.ics', '#8E24AA', 0)", [user]).unwrap();
        let id = conn.last_insert_rowid();
        davit::subs::store(&conn, id, feed).unwrap();
        id
    };
    let list = s.api("GET", "/api/subscriptions", &cookie, Value::Null).await.json();
    assert_eq!((list["subscriptions"][0]["name"].as_str(), list["subscriptions"][0]["everyHours"].as_i64()), (Some("Family"), Some(6)));
    let r = s.api("GET", "/api/events?from=2026-12-01&to=2027-01-01&tz=UTC", &cookie, Value::Null).await.json();
    let mine: Vec<String> = r["events"].as_array().unwrap().iter().filter(|e| e["subId"] == json!(sub)).map(|e| format!("{} {}", e["start"].as_str().unwrap(), e["title"].as_str().unwrap())).collect();
    let mut mine = mine;
    mine.sort();
    assert_eq!(mine, vec!["2026-12-01 Bins out", "2026-12-08 Bins out", "2026-12-10T18:00 Recital", "2026-12-15 Bins out", "2026-12-22 Bins out"]);
    let recital = r["events"].as_array().unwrap().iter().find(|e| e["title"] == json!("Recital")).unwrap().clone();
    let card = s.api("GET", &format!("/api/subscribed/{}?tz=UTC", recital["id"]), &cookie, Value::Null).await.json();
    assert_eq!(card["event"]["title"], json!("Recital"));

    // Copied into an own calendar it becomes an ordinary, editable event.
    let cal = s.api("GET", "/api/calendars", &cookie, Value::Null).await.json()["calendars"][0]["id"].as_i64().unwrap();
    let copy = s.api("POST", &format!("/api/subscribed/{}/copy", recital["id"]), &cookie, json!({ "calId": cal })).await.json();
    let own = s.api("GET", &format!("/api/events/{}", copy["id"]), &cookie, Value::Null).await.json();
    assert_eq!(own["event"]["title"], json!("Recital"));
    assert!(s.dav("PROPFIND", CAL, &[("Depth", "1")], "").await.body.contains(".ics"), "and syncs to phones");

    // Another account sees none of it; unsubscribing removes the events.
    s.api("POST", "/api/users", &cookie, json!({ "username": "cy", "password": "a long enough one", "confirm": PASSWORD })).await;
    let cy = s.api("POST", "/api/login", "", json!({ "username": "cy", "password": "a long enough one" })).await.headers[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(s.api("GET", &format!("/api/subscribed/{}", recital["id"]), &cy, Value::Null).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.api("DELETE", &format!("/api/subscriptions/{sub}"), &cy, Value::Null).await.status, StatusCode::NOT_FOUND);
    assert_eq!(s.api("DELETE", &format!("/api/subscriptions/{sub}"), &cookie, Value::Null).await.status, StatusCode::OK);
    let r = s.api("GET", "/api/events?from=2026-12-01&to=2027-01-01&tz=UTC", &cookie, Value::Null).await.json();
    assert!(r["events"].as_array().unwrap().iter().all(|e| e["subId"].is_null()));
}

/// A mail server for tests: accepts everything and keeps each message.
fn fake_smtp() -> (u16, std::sync::Arc<parking_lot::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let got = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let keep = got.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let keep = keep.clone();
            std::thread::spawn(move || {
                let mut out = stream.try_clone().unwrap();
                let mut reader = BufReader::new(stream);
                let _ = out.write_all(b"220 test ESMTP\r\n");
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let cmd = line.trim_end().to_ascii_uppercase();
                    let answer: &[u8] = if cmd.starts_with("EHLO") {
                        b"250-test\r\n250 AUTH PLAIN LOGIN\r\n"
                    } else if cmd.starts_with("AUTH") {
                        b"235 ok\r\n"
                    } else if cmd == "DATA" {
                        let _ = out.write_all(b"354 go\r\n");
                        let mut msg = String::new();
                        let mut l = String::new();
                        while reader.read_line(&mut l).unwrap_or(0) > 0 && l != ".\r\n" {
                            msg.push_str(&l);
                            l.clear();
                        }
                        keep.lock().push(msg);
                        b"250 queued\r\n"
                    } else if cmd == "QUIT" {
                        let _ = out.write_all(b"221 bye\r\n");
                        break;
                    } else {
                        b"250 ok\r\n"
                    };
                    let _ = out.write_all(answer);
                    line.clear();
                }
            });
        }
    });
    (port, got)
}

/// A message as sent, with its parts' encodings undone, for searching.
fn readable(raw: &str) -> String {
    let parsed = mail_parser::MessageParser::default().parse(raw.as_bytes()).unwrap();
    let mut out = format!("Subject: {}\nTo: {:?}\n", parsed.subject().unwrap_or(""), parsed.to().and_then(|t| t.first()).and_then(|a| a.address()));
    for part in &parsed.parts {
        out.push_str(&String::from_utf8_lossy(part.contents()).replace("\r\n ", ""));
    }
    out
}

#[tokio::test]
async fn invitations_by_email() {
    let s = server();
    let cookie = s.login().await;
    let (port, outbox) = fake_smtp();
    // Mail settings; the password is never sent back.
    let r = s.api("PUT", "/api/mail", &cookie, json!({ "name": "Ada", "address": "ada@example.com", "smtpHost": "127.0.0.1", "smtpPort": port, "smtpSecurity": "none", "secret": "app pass" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let got = s.api("GET", "/api/mail", &cookie, Value::Null).await;
    assert!(got.json()["configured"].as_bool().unwrap() && !got.body.contains("app pass") && !got.body.contains("secret"));

    // An event with a guest, sent.
    let cal = s.api("GET", "/api/calendars", &cookie, Value::Null).await.json()["calendars"][0]["id"].as_i64().unwrap();
    let form = json!({ "title": "Planning", "start": "2026-03-02T10:00", "end": "2026-03-02T11:00", "timezone": "UTC", "busy": true, "status": "confirmed",
        "guests": [{ "email": "sam@example.com", "name": "Sam" }] });
    let r = s.api("POST", &format!("/api/calendars/{cal}/events"), &cookie, json!({ "tz": "UTC", "event": form, "notify": true })).await.json();
    assert_eq!(r["mailed"]["sent"], json!(1), "{r}");
    let id = r["id"].as_i64().unwrap();
    let first = readable(&outbox.lock()[0]);
    assert!(first.contains("Subject: Invitation: Planning") && first.contains("sam@example.com") && first.contains("METHOD:REQUEST") && first.contains("ORGANIZER;CN=Ada:mailto:ada@example.com"), "{first}");

    // Kim replaces Sam: Kim is invited, Sam is told it is off for them.
    let open = s.api("GET", &format!("/api/events/{id}?tz=UTC"), &cookie, Value::Null).await.json();
    assert_eq!(open["event"]["organizer"], json!("ada@example.com"));
    let mut changed = open["event"].clone();
    changed["guests"] = json!([{ "email": "kim@example.com", "name": "" }]);
    let r = s.api("PUT", &format!("/api/events/{id}"), &cookie, json!({ "etag": open["etag"], "tz": "UTC", "event": changed, "notify": true })).await.json();
    assert_eq!(r["mailed"]["sent"], json!(2), "{r}");
    let sent: Vec<String> = outbox.lock()[1..].iter().map(|m| readable(m)).collect();
    assert!(sent.iter().any(|m| m.contains("Invitation: Planning") && m.contains("Some(\"kim@example.com\")")), "{sent:?}");
    assert!(sent.iter().any(|m| m.contains("Cancelled: Planning") && m.contains("Some(\"sam@example.com\")") && m.contains("METHOD:CANCEL")), "{sent:?}");
    // Only a guest added: only they are emailed; the others hear nothing.
    let open = s.api("GET", &format!("/api/events/{id}?tz=UTC"), &cookie, Value::Null).await.json();
    let mut more = open["event"].clone();
    more["guests"] = json!([{ "email": "kim@example.com" }, { "email": "ada.other@example.net", "name": "Ada (work)" }]);
    let r = s.api("PUT", &format!("/api/events/{id}"), &cookie, json!({ "etag": open["etag"], "tz": "UTC", "event": more, "notify": true })).await.json();
    assert_eq!(r["mailed"]["sent"], json!(1), "one of the account's other addresses can be invited: {r}");
    assert!(readable(outbox.lock().last().unwrap()).contains("Some(\"ada.other@example.net\")"));
    let open = s.api("GET", &format!("/api/events/{id}?tz=UTC"), &cookie, Value::Null).await.json();
    let mut fewer = open["event"].clone();
    fewer["guests"] = json!([{ "email": "kim@example.com" }]);
    s.api("PUT", &format!("/api/events/{id}"), &cookie, json!({ "etag": open["etag"], "tz": "UTC", "event": fewer, "notify": true })).await;
    assert!(readable(outbox.lock().last().unwrap()).contains("Cancelled"), "taken off: a cancellation");
    // Saved without sending: nothing goes out.
    let open = s.api("GET", &format!("/api/events/{id}?tz=UTC"), &cookie, Value::Null).await.json();
    let mut quiet = open["event"].clone();
    quiet["location"] = json!("Room 4");
    let sent_so_far = outbox.lock().len();
    let r = s.api("PUT", &format!("/api/events/{id}"), &cookie, json!({ "etag": open["etag"], "tz": "UTC", "event": quiet })).await.json();
    assert!(r["mailed"].is_null());
    assert_eq!(outbox.lock().len(), sent_so_far);

    // Kim's answer arrives by email; only a message from Kim counts.
    let reply = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:UID_HERE\r\nDTSTAMP:20260101T000000Z\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:kim@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    {
        let conn = s.state.db.lock();
        let user = davit::db::user_by_name(&conn, "ada").unwrap().unwrap();
        let settings = davit::mail::settings(&conn, user.id).unwrap().unwrap();
        let uid = davit::cal::event(&conn, user.id, id).unwrap().unwrap().uid;
        let reply = reply.replace("UID_HERE", &uid);
        assert_eq!(davit::mail::apply(&conn, &user, &settings, "mallory@example.com", &reply).unwrap(), Err("a reply sent from an address that is not among the guests"));
        assert_eq!(davit::mail::apply(&conn, &user, &settings, "kim@example.com", &reply).unwrap(), Ok("reply"));
        assert!(davit::mail::apply(&conn, &user, &settings, "kim@example.com", &reply).unwrap().is_err(), "the same answer twice changes nothing");
    }
    let open = s.api("GET", &format!("/api/events/{id}?tz=UTC"), &cookie, Value::Null).await.json();
    assert_eq!(open["event"]["guests"][0]["status"], json!("accepted"));

    // Deleting, with cancellations.
    let r = s.api("POST", &format!("/api/events/{id}/delete"), &cookie, json!({ "tz": "UTC", "notify": true })).await.json();
    assert_eq!(r["mailed"]["sent"], json!(1));
    assert!(readable(outbox.lock().last().unwrap()).contains("Cancelled: Planning"));

    // An invitation from someone else arrives; answering it emails them.
    let invite = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:boss-1\r\nDTSTAMP:20260101T000000Z\r\nDTSTART:20260310T150000Z\r\nDTEND:20260310T160000Z\r\nSUMMARY:Review\r\nORGANIZER;CN=Boss:mailto:boss@example.com\r\nATTENDEE;RSVP=TRUE:mailto:ada@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    {
        let conn = s.state.db.lock();
        let user = davit::db::user_by_name(&conn, "ada").unwrap().unwrap();
        let settings = davit::mail::settings(&conn, user.id).unwrap().unwrap();
        assert_eq!(davit::mail::apply(&conn, &user, &settings, "someone@example.com", invite).unwrap(), Err("an invitation not sent by its organiser"));
        assert_eq!(davit::mail::apply(&conn, &user, &settings, "boss@example.com", invite).unwrap(), Ok("invitation"));
    }
    let list = s.api("GET", "/api/events?from=2026-03-10&to=2026-03-11&tz=UTC", &cookie, Value::Null).await.json();
    let review = list["events"].as_array().unwrap().iter().find(|e| e["title"] == json!("Review")).unwrap().clone();
    assert_eq!(review["rsvp"], json!("needs-action"));
    let before = outbox.lock().len();
    let r = s.api("POST", &format!("/api/events/{}/reply", review["id"]), &cookie, json!({ "answer": "accepted" })).await.json();
    assert_eq!(r["mailed"]["sent"], json!(1), "{r}");
    let answer = readable(&outbox.lock()[before]);
    assert!(answer.contains("Subject: Accepted: Review") && answer.contains("METHOD:REPLY") && answer.contains("PARTSTAT=ACCEPTED") && answer.contains("boss@example.com"), "{answer}");
}

// ------------------------------------------------------------ dashboards

impl Server {
    async fn with_key(&self, path: &str, key: &str) -> Reply {
        self.send(Request::builder().uri(path).header("x-api-key", key).body(Body::empty()).unwrap()).await
    }
}

#[tokio::test]
async fn a_dashboard_key_reads_its_own_account_and_nothing_else() {
    let s = server();
    let cookie = s.login().await;
    let made = s.api("POST", "/api/account/dashboard-keys", &cookie, json!({ "label": "Homepage", "timezone": "UTC" })).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);
    let key = made.json()["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("davit_"));

    // Something to count: two contacts (one a birthday tomorrow), an all-day
    // event today and a meeting tomorrow.
    let today = chrono::Utc::now().date_naive();
    let tomorrow = today + chrono::Duration::days(1);
    let bday = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:bd\r\nFN:Ada Lovelace\r\nBDAY:1990-{}\r\nCATEGORIES:starred\r\nEND:VCARD\r\n", tomorrow.format("%m-%d"));
    assert_eq!(s.dav("PUT", &format!("{BOOK}bd.vcf"), &[], &bday).await.status, StatusCode::CREATED);
    assert_eq!(s.dav("PUT", &format!("{BOOK}a.vcf"), &[], CARD).await.status, StatusCode::CREATED);
    let all_day = event("e1", "Holiday", &format!("DTSTART;VALUE=DATE:{}\r\n", today.format("%Y%m%d")));
    assert_eq!(s.dav("PUT", &format!("{CAL}e1.ics"), &[], &all_day).await.status, StatusCode::CREATED);
    let meeting = event("e2", "Dentist", &format!("DTSTART:{0}T100000Z\r\nDTEND:{0}T110000Z\r\n", tomorrow.format("%Y%m%d")));
    assert_eq!(s.dav("PUT", &format!("{CAL}e2.ics"), &[], &meeting).await.status, StatusCode::CREATED);

    let r = s.with_key("/api/dashboard", &key).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let d = r.json();
    assert_eq!((d["contacts"].as_i64(), d["starred"].as_i64(), d["books"].as_i64()), (Some(2), Some(1), Some(1)), "{d}");
    assert_eq!((d["events_today"].as_i64(), d["events_week"].as_i64(), d["birthdays_week"].as_i64()), (Some(1), Some(2), Some(1)), "{d}");
    assert_eq!(d["next"], json!("Tomorrow 10:00 · Dentist"));
    assert_eq!(d["next_birthday"], json!(format!("Ada Lovelace turns {} · Tomorrow", tomorrow.year() - 1990)));
    assert_eq!(d["sync_clients"], json!(1));
    assert!(d["status"].as_str().unwrap().starts_with("ok") || d["status"].as_str().unwrap().starts_with("warn"), "{d}");
    assert_eq!(d["last_backup"], Value::Null, "server details are for administrators");

    let today_list = s.with_key("/api/dashboard/today?idle=Nothing+today", &key).await.json();
    assert_eq!(today_list["items"][0]["line"], json!("All day · Holiday"), "{today_list}");
    let coming = s.with_key("/api/dashboard/upcoming?clock=12", &key).await.json();
    assert_eq!(coming["items"][1]["label"], json!("Tomorrow 10:00 AM"), "{coming}");
    let dates = s.with_key("/api/dashboard/birthdays?days=3", &key).await.json();
    assert_eq!((dates["items"][0]["name"].as_str(), dates["items"][0]["in_days"].as_i64()), (Some("Ada Lovelace"), Some(1)), "{dates}");

    // The same key as a bearer token works here, and nowhere else: not on
    // the web API, not for sync, whichever way it is sent.
    let bearer = |path: &str| Request::builder().uri(path).header(header::AUTHORIZATION, format!("Bearer {key}")).body(Body::empty()).unwrap();
    assert_eq!(s.send(bearer("/api/dashboard")).await.status, StatusCode::OK);
    assert_eq!(s.send(bearer("/api/session")).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(s.with_key("/api/account/dashboard-keys", &key).await.status, StatusCode::UNAUTHORIZED);
    let book = s.api("GET", "/api/session", &cookie, Value::Null).await.json()["books"][0]["id"].as_i64().unwrap();
    assert_eq!(s.with_key(&format!("/api/books/{book}/contacts"), &key).await.status, StatusCode::UNAUTHORIZED);
    let basic = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("ada:{key}")));
    let r = s.send(Request::builder().method("PROPFIND").uri(BOOK).header(header::AUTHORIZATION, basic).body(Body::empty()).unwrap()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "a dashboard key is not a sync password");
    assert_eq!(s.send(Request::builder().method("PROPFIND").uri(BOOK).header(header::AUTHORIZATION, format!("Bearer {key}")).body(Body::empty()).unwrap()).await.status, StatusCode::UNAUTHORIZED);

    // Another account's key sees that account only.
    let bob = db::user_by_name(&s.state.db.lock(), "bob").unwrap().unwrap();
    let Ok((_, bob_key)) = davit::dash::create(&s.state.db.lock(), bob.id, "Bob's", "UTC") else { panic!("no key for bob") };
    let b = s.with_key("/api/dashboard", &bob_key).await.json();
    assert_eq!((b["contacts"].as_i64(), b["events_week"].as_i64()), (Some(0), Some(0)), "{b}");

    // Signed in to the page, the owner reads the same without a key.
    assert_eq!(s.api("GET", "/api/dashboard", &cookie, Value::Null).await.json()["contacts"], json!(2));
    assert_eq!(s.send(Request::builder().uri("/api/dashboard").body(Body::empty()).unwrap()).await.status, StatusCode::UNAUTHORIZED);

    // Listed for its owner, with when it was last used; revoked, it stops.
    let keys = s.api("GET", "/api/account/dashboard-keys", &cookie, Value::Null).await.json();
    assert_eq!((keys["keys"].as_array().unwrap().len(), keys["keys"][0]["label"].as_str()), (1, Some("Homepage")));
    assert!(keys["keys"][0]["lastUsed"].is_i64());
    assert!(!keys.to_string().contains(&key), "the key itself is never shown again");
    let id = keys["keys"][0]["id"].as_i64().unwrap();
    assert_eq!(s.api("DELETE", &format!("/api/account/dashboard-keys/{id}"), &cookie, Value::Null).await.status, StatusCode::OK);
    assert_eq!(s.with_key("/api/dashboard", &key).await.status, StatusCode::UNAUTHORIZED);
    let audit = s.api("GET", "/api/account/security", &cookie, Value::Null).await.json()["audit"].to_string();
    assert!(audit.contains("dashboard-key-created") && audit.contains("dashboard-key-revoked"), "{audit}");
}

#[tokio::test]
async fn wrong_dashboard_keys_lock_out_the_guesser() {
    let s = server();
    for _ in 0..6 {
        assert_eq!(s.with_key("/api/dashboard", "davit_wrong").await.status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(s.with_key("/api/dashboard", "davit_wrong").await.status, StatusCode::TOO_MANY_REQUESTS);
}
