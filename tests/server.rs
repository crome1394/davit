//! Drives the whole router the way a sync client and the web UI do.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine as _;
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

    let r = s.dav("PROPFIND", "/dav/principals/ada/", &[("depth", "0")], &propfind("<C:addressbook-home-set/><x:calendar-home-set xmlns:x=\"urn:ietf:params:xml:ns:caldav\"/>")).await;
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

