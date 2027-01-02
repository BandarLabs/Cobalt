//! Each route against a computer made of folders: readers that are plugged
//! in and pulled out, a signed fixture catalog, and a stand-in for the kobo
//! command that records exactly how it was run.

use serde_json::json;

use super::super::server::Limits;
use super::super::testing::{
    make_desk, picture, picture_address, query_value, quick, Desk, Running, CLARA_BW,
    CLARA_HD_NEWER, FIRMWARE_FIVE,
};
use super::*;

fn running(name: &str) -> (Running, Desk) {
    let (machine, desk) = make_desk(name);
    (Running::start(machine, Limits::default(), quick()), desk)
}

fn volume_body(volume: &Path) -> String {
    json!({ "volume": volume.to_string_lossy() }).to_string()
}

#[test]
fn the_state_names_each_reader_and_how_its_cobalt_stands_without_its_serial() {
    let (running, desk) = running("state");
    let page = running.open();
    let empty = page.get("/api/state").json();
    assert_eq!(empty["readers"], json!([]));
    assert_eq!(empty["computer"]["release"], "0.3.37");
    assert_eq!(empty["computer"]["release_problem"], Value::Null);
    assert_eq!(empty["jobs"], json!([]));
    assert_eq!(empty["api"], 1);
    assert!(["macos", "linux", "windows"].contains(&empty["computer"]["os"].as_str().expect("os")));
    assert_eq!(empty["attached"], Value::Null);
    assert_eq!(empty["blocked"], json!([]));

    let fresh = desk.plug("fresh", CLARA_BW, None);
    let behind = desk.plug("behind", CLARA_BW, Some("0.3.30"));
    desk.plug("current", CLARA_BW, Some("0.3.37"));
    desk.plug("ahead", CLARA_BW, Some("0.4.0"));
    desk.plug("untested", CLARA_HD_NEWER, None);
    desk.plug("five", FIRMWARE_FIVE, None);
    desk.plug(
        "unknown",
        "N999000000000,4.9.77,4.45.23697,4.9.77,4.9.77,00000000-0000-0000-0000-000000000999",
        None,
    );
    let reply = page.get("/api/state");
    assert!(
        !reply.body.contains("N365410043013"),
        "the serial is not shown"
    );
    assert!(!reply.body.contains("410043013"));
    let state = reply.json();
    let reader = |name: &str| {
        state["readers"]
            .as_array()
            .expect("readers")
            .iter()
            .find(|reader| {
                reader["volume"]
                    .as_str()
                    .is_some_and(|volume| volume.ends_with(name))
            })
            .unwrap_or_else(|| panic!("no reader called {name}"))
            .clone()
    };

    let found = reader("fresh");
    assert_eq!(found["volume"], fresh.to_string_lossy().as_ref());
    assert_eq!(found["model"], "Kobo Clara BW");
    assert_eq!(found["model_code"], "N365");
    assert_eq!(found["firmware"], "4.45.23697");
    assert_eq!(found["supported"], true);
    assert_eq!(found["refusal"], Value::Null);
    assert_eq!(found["untested"], Value::Null);
    assert_eq!(found["cobalt"], Value::Null);
    assert_eq!(found["standing"], "absent");
    assert_eq!(found["free_bytes"], 1_000_000_000_u64);
    assert_eq!(found["writable"], true);

    let found = reader("behind");
    assert_eq!(found["volume"], behind.to_string_lossy().as_ref());
    assert_eq!(found["cobalt"]["cobalt_version"], "0.3.30");
    assert_eq!(found["cobalt"]["channel"], "stable");
    assert_eq!(found["standing"], "behind");
    assert_eq!(reader("current")["standing"], "current");
    assert_eq!(reader("ahead")["standing"], "ahead");

    let found = reader("untested");
    assert_eq!(found["model"], "Kobo Clara HD");
    assert_eq!(found["supported"], true);
    assert!(found["untested"]
        .as_str()
        .expect("a note")
        .starts_with("untested firmware."));

    // Refused with the reason the command itself gives.
    let found = reader("five");
    assert_eq!(found["supported"], false);
    assert!(found["refusal"]
        .as_str()
        .expect("a reason")
        .starts_with("firmware 5.2.190625 cannot start Cobalt"));
    assert_eq!(found["model"], "Kobo Clara BW");

    let found = reader("unknown");
    assert_eq!(found["model"], "Kobo, model code N999");
    assert_eq!(found["supported"], true);
    assert!(found["untested"]
        .as_str()
        .expect("a note")
        .starts_with("untested model."));

    // A reader that is pulled out is gone from the next answer.
    desk.plugged.lock().expect("plugged").clear();
    assert_eq!(page.get("/api/state").json()["readers"], json!([]));
}

#[test]
fn a_computer_with_no_release_says_why_and_a_cobalt_that_cannot_name_itself_is_a_problem() {
    let (mut machine, desk) = make_desk("state-problems");
    machine.release = Err("There is no release here.".to_owned());
    desk.plug("installed", CLARA_BW, Some("0.3.30"));
    desk.plug("broken", CLARA_BW, Some("not a version"));
    let running = Running::start(machine, Limits::default(), quick());
    let page = running.open();
    let state = page.get("/api/state").json();
    assert_eq!(state["computer"]["release"], Value::Null);
    assert_eq!(
        state["computer"]["release_problem"],
        "There is no release here."
    );
    let readers = state["readers"].as_array().expect("readers");
    let installed = readers
        .iter()
        .find(|reader| reader["cobalt"].is_object())
        .expect("the installed one");
    assert_eq!(installed["standing"], "unknown");
    let broken = readers
        .iter()
        .find(|reader| reader["cobalt_problem"].is_string())
        .expect("the broken one");
    assert_eq!(broken["cobalt"], Value::Null);
    assert!(broken["cobalt_problem"]
        .as_str()
        .expect("a problem")
        .contains("Couldn’t identify the installed Cobalt version"));
}

#[test]
fn usb_state_and_install_plan_warn_about_trial_readers_but_removal_stays_available() {
    let (running, desk) = running("trial-readers");
    let page = running.open();
    for (prefix, code, model) in [
        ("N782", 377, "Kobo Forma"),
        ("N236", 379, "Kobo Aura Edition 2 v2"),
        ("N867", 378, "Kobo Aura H2O Edition 2 v2"),
    ] {
        let line = format!("{prefix}002000000,4.1.15,4.38.23852,4.1.15,4.1.15,00000000-0000-0000-0000-000000000{code}");
        let volume = desk.plug(prefix, &line, None);
        let state = page.get("/api/state").json();
        let reader = state["readers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["model_code"] == prefix)
            .unwrap();
        assert_eq!(reader["model"], model);
        let asked = query_value(&volume.to_string_lossy());
        let plan = page.get(&format!("/api/plan?volume={asked}")).json();
        assert_eq!(plan["untested"], reader["untested"]);
        let warning = plan["untested"].as_str().unwrap();
        assert!(warning.contains("Experimental") && warning.contains("power button"));
        let undo = page.get(&format!("/api/plan?volume={asked}&undo=1")).json();
        assert_eq!(undo["untested"], Value::Null);
    }
}

#[test]
fn the_mac_installer_does_not_promise_support_for_an_unknown_aura_revision() {
    let (running, desk) = running("aura-without-product");
    let page = running.open();
    let volume = desk.plug("aura", "N236123456789,4.1.15,4.38.23852", None);
    let state = page.get("/api/state").json();
    let reader = &state["readers"][0];
    assert_eq!(reader["model"], "Kobo Aura Edition 2 (revision unknown)");
    let asked = query_value(&volume.to_string_lossy());
    assert_eq!(reader["supported"], false);
    assert!(reader["refusal"]
        .as_str()
        .unwrap()
        .contains("Aura revision"));
    let plan = page.get(&format!("/api/plan?volume={asked}"));
    assert_eq!(plan.status, 409);
    let undo = page.get(&format!("/api/plan?volume={asked}&undo=1")).json();
    assert_eq!(undo["undo"], true);
}

#[test]
fn the_plan_is_the_dry_run_one_change_to_an_entry_for_installing_and_for_removing() {
    let (running, desk) = running("plan");
    let page = running.open();
    let volume = desk.plug("reader", CLARA_HD_NEWER, None);
    let asked = query_value(&volume.to_string_lossy());

    let plan = page.get(&format!("/api/plan?volume={asked}")).json();
    assert_eq!(plan["undo"], false);
    assert_eq!(plan["release"], "0.3.37");
    let lines: Vec<&str> = plan["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(lines[0].starts_with("would install Cobalt into "));
    assert!(lines[0].ends_with(".adds/cobalt"));
    assert!(lines
        .iter()
        .any(|line| line.starts_with("would enable the firmware's root SSH server")));
    assert!(lines
        .last()
        .expect("a last line")
        .starts_with("nothing outside the book partition"));
    assert!(lines
        .iter()
        .all(|line| !line.starts_with(' ') && !line.is_empty()));
    assert!(plan["untested"]
        .as_str()
        .expect("the note setup would give")
        .starts_with("untested firmware."));

    let undo = page.get(&format!("/api/plan?volume={asked}&undo=1")).json();
    assert_eq!(undo["undo"], true);
    assert_eq!(undo["untested"], Value::Null);
    let lines: Vec<&str> = undo["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(lines[0].starts_with("would remove managed Cobalt trees under "));
    // A line the terminal wrapped is one entry again.
    assert!(lines[0].contains("after moving any owner folders into a free"));
    assert_eq!(
        lines.last().copied(),
        Some("nothing else on the reader is touched")
    );

    // A reader the command would refuse has no install plan, and says why.
    let five = desk.plug("five", FIRMWARE_FIVE, None);
    let asked = query_value(&five.to_string_lossy());
    let refused = page.get(&format!("/api/plan?volume={asked}"));
    assert_eq!(refused.status, 409);
    assert!(refused.error().contains("cannot start Cobalt"));
    // It can still be asked what removing would do.
    assert_eq!(
        page.get(&format!("/api/plan?volume={asked}&undo=1")).status,
        200
    );
    assert_eq!(page.get("/api/plan").status, 400);
}

#[test]
fn a_reader_the_server_did_not_find_for_itself_is_never_acted_on() {
    let (running, desk) = running("named-reader");
    let page = running.open();
    desk.plug("plugged", CLARA_BW, Some("0.3.30"));
    // A folder that is a reader in every way except being one this server
    // found: made the same way, then unplugged.
    let elsewhere = desk.plug("elsewhere", CLARA_BW, Some("0.3.30"));
    desk.plugged.lock().expect("plugged").pop();
    let before = Desk::listing(&desk.root);
    let body = json!({
        "volume": elsewhere.to_string_lossy(),
        "ids": ["almanac"],
        "id": "almanac",
    })
    .to_string();
    for path in [
        "/api/reader/install",
        "/api/reader/remove",
        "/api/reader/eject",
        "/api/apps/catalog",
        "/api/apps/install",
        "/api/apps/remove",
    ] {
        let reply = page.post(path, &body);
        assert_eq!(reply.status, 404, "{path}: {}", reply.body);
        assert!(reply.error().contains("no longer connected"));
    }
    let asked = query_value(&elsewhere.to_string_lossy());
    assert_eq!(page.get(&format!("/api/apps?volume={asked}")).status, 404);
    assert_eq!(page.get(&format!("/api/plan?volume={asked}")).status, 404);
    // Nor is one named by a path that only resembles a found one.
    let near = format!("{}/../plugged", elsewhere.to_string_lossy());
    assert_eq!(
        page.post("/api/reader/eject", &json!({ "volume": near }).to_string())
            .status,
        404
    );
    assert!(desk.commands().is_empty());
    assert!(desk.ejected.lock().expect("ejected").is_empty());
    assert!(desk.fetched.lock().expect("fetched").is_empty());
    assert_eq!(Desk::listing(&desk.root), before);
}

#[cfg(unix)]
#[test]
fn installing_updating_and_removing_cobalt_run_setup_with_its_confirmation_given() {
    let (running, desk) = running("setup-jobs");
    let page = running.open();
    let fresh = desk.plug("fresh", CLARA_BW, None);
    let reply = page.post("/api/reader/install", &volume_body(&fresh));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Installing Cobalt");
    assert_eq!(report["kind"], "reader");
    assert_eq!(report["ok"], true);
    let said = report["text"].as_str().expect("text");
    assert!(said.contains("ran: setup --yes --non-interactive --volume "));
    assert!(said.contains("kobo: said on the error stream"));
    assert_eq!(
        desk.commands(),
        [format!(
            "setup --yes --non-interactive --volume {}",
            fresh.display()
        )]
    );

    let installed = desk.plug("installed", CLARA_BW, Some("0.3.30"));
    let reply = page.post("/api/reader/install", &volume_body(&installed));
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Updating Cobalt");
    let same = desk.plug("same", CLARA_BW, Some("0.3.37"));
    let reply = page.post("/api/reader/install", &volume_body(&same));
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Installing Cobalt again");

    let reply = page.post("/api/reader/remove", &volume_body(&installed));
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Removing Cobalt");
    assert_eq!(
        desk.commands().last().expect("a run"),
        &format!(
            "setup --undo --yes --non-interactive --volume {}",
            installed.display()
        )
    );

    // The jobs are in the state a reloaded page starts from.
    let jobs = page.get("/api/state").json()["jobs"].clone();
    assert_eq!(jobs.as_array().expect("jobs").len(), 4);
    assert_eq!(jobs[3]["title"], "Removing Cobalt");
    assert_eq!(jobs[3]["running"], false);
}

#[cfg(unix)]
#[test]
fn a_setup_that_fails_is_a_failed_job_that_keeps_what_the_command_said() {
    let (running, desk) = running("setup-fails");
    let page = running.open();
    std::fs::write(desk.root.join("kobo.status"), "3").expect("status");
    let volume = desk.plug("reader", CLARA_BW, None);
    let reply = page.post("/api/reader/install", &volume_body(&volume));
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["ok"], false);
    assert_eq!(report["code"], 3);
    assert!(report["text"]
        .as_str()
        .expect("text")
        .contains("kobo: said on the error stream"));
}

#[cfg(unix)]
#[test]
fn a_release_named_on_the_command_line_is_the_one_setup_is_told_to_install() {
    let (mut machine, desk) = make_desk("setup-release-dir");
    machine.release_dir = Some(PathBuf::from("/releases/0.3.37-stable"));
    let running = Running::start(machine, Limits::default(), quick());
    let page = running.open();
    let volume = desk.plug("reader", CLARA_BW, None);
    let reply = page.post("/api/reader/install", &volume_body(&volume));
    page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(
        desk.commands(),
        [format!(
            "setup --yes --non-interactive --volume {} --release-dir /releases/0.3.37-stable",
            volume.display()
        )]
    );
}

#[test]
fn cobalt_is_not_installed_on_a_reader_it_cannot_start_on_or_from_a_computer_with_no_release() {
    let (running, desk) = running("install-refused");
    let page = running.open();
    let five = desk.plug("five", FIRMWARE_FIVE, None);
    let reply = page.post("/api/reader/install", &volume_body(&five));
    assert_eq!(reply.status, 409);
    assert!(reply.error().contains("cannot start Cobalt"));

    let (mut machine, other) = make_desk("install-no-release");
    machine.release = Err("There is no release here.".to_owned());
    let volume = other.plug("reader", CLARA_BW, None);
    let without = Running::start(machine, Limits::default(), quick());
    let reply = without
        .open()
        .post("/api/reader/install", &volume_body(&volume));
    assert_eq!(reply.status, 409);
    assert_eq!(reply.error(), "There is no release here.");
    assert!(desk.commands().is_empty());
    assert!(other.commands().is_empty());
}

#[test]
fn ejecting_ejects_the_named_reader_and_a_failure_is_answered_with_its_reason() {
    let (running, desk) = running("eject");
    let volume = desk.plug("reader", CLARA_BW, None);
    desk.plug("another", CLARA_BW, None);
    let reply = running
        .open()
        .post("/api/reader/eject", &volume_body(&volume));
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["ejected"], true);
    assert_eq!(*desk.ejected.lock().expect("ejected"), [volume]);

    let (mut machine, desk) = make_desk("eject-fails");
    machine.eject = Box::new(|_| Err(console::target("a window is still using the volume")));
    let volume = desk.plug("reader", CLARA_BW, None);
    let failing = Running::start(machine, Limits::default(), quick());
    let reply = failing
        .open()
        .post("/api/reader/eject", &volume_body(&volume));
    assert_eq!(reply.status, 500);
    // Said as the owner should read it, without the category the command
    // line tags its errors with.
    assert_eq!(reply.error(), "a window is still using the volume");
}

#[test]
fn apps_are_listed_installed_updated_and_removed_through_the_signed_catalog() {
    let (running, desk) = running("apps");
    let page = running.open();
    let volume = desk.plug("reader", CLARA_BW, Some("0.3.37"));
    let asked = query_value(&volume.to_string_lossy());

    let installed = page.get(&format!("/api/apps?volume={asked}")).json();
    assert_eq!(installed["apps"], json!([]));
    assert_eq!(installed["reader"]["cobalt_version"], "0.3.37");
    assert!(
        desk.fetched.lock().expect("fetched").is_empty(),
        "no network"
    );

    let catalog = page.post("/api/apps/catalog", &volume_body(&volume)).json();
    let titles: Vec<&str> = catalog["apps"]
        .as_array()
        .expect("apps")
        .iter()
        .filter_map(|app| app["title"].as_str())
        .collect();
    assert_eq!(titles, ["Almanac", "Orrery", "Tide Table"]);
    assert_eq!(catalog["apps"][0]["installed_version"], Value::Null);
    assert_eq!(catalog["apps"][0]["runs_on_this_reader"], true);
    assert_eq!(catalog["apps"][1]["runs_on_this_reader"], false);
    assert_eq!(catalog["apps"][1]["minimum_cobalt_version"], "999.0.0");

    let body = json!({
        "volume": volume.to_string_lossy(),
        "ids": ["almanac", "orrery", "sundial"],
    })
    .to_string();
    let reply = page.post("/api/apps/install", &body);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    let said = report["text"].as_str().expect("text");
    assert!(said.contains("Installed Almanac 1.0.0."));
    assert!(
        said.contains("Orrery 2.0.0 needs Cobalt 999.0.0 or newer, and this reader has 0.3.37.")
    );
    assert!(said.contains("The catalog has no app with the id sundial."));
    assert_eq!(report["ok"], false, "two of the three failed");
    assert_eq!(report["title"], "Installing apps");

    let installed = page.get(&format!("/api/apps?volume={asked}")).json();
    assert_eq!(installed["apps"][0]["id"], "almanac");
    assert_eq!(installed["apps"][0]["installed_version"], "1.0.0");

    let body = json!({ "volume": volume.to_string_lossy(), "id": "almanac" }).to_string();
    let removed = page.post("/api/apps/remove", &body);
    assert_eq!(removed.status, 200, "{}", removed.body);
    let removed = removed.json();
    assert_eq!(removed["removed"]["title"], "Almanac");
    assert_eq!(removed["apps"], json!([]));
    let again = page.post("/api/apps/remove", &body);
    assert_eq!(again.status, 404);
    assert_eq!(again.kind(), "not_found");
    assert_eq!(again.error(), "almanac is not installed on this reader.");
}

#[test]
fn an_install_names_apps_by_valid_ids_and_a_reader_without_cobalt_has_no_apps() {
    let (running, desk) = running("apps-refused");
    let page = running.open();
    let volume = desk.plug("reader", CLARA_BW, Some("0.3.37"));
    for ids in [
        json!([]),
        json!(["../almanac"]),
        json!(["Almanac"]),
        json!(["almanac", 7]),
        json!("almanac"),
        json!(vec!["almanac"; 129]),
    ] {
        let body = json!({ "volume": volume.to_string_lossy(), "ids": ids }).to_string();
        assert_eq!(page.post("/api/apps/install", &body).status, 400, "{ids}");
    }
    let body = json!({ "volume": volume.to_string_lossy(), "id": "../../etc" }).to_string();
    assert_eq!(page.post("/api/apps/remove", &body).status, 400);
    assert!(desk.fetched.lock().expect("fetched").is_empty());

    let bare = desk.plug("bare", CLARA_BW, None);
    let asked = query_value(&bare.to_string_lossy());
    let reply = page.get(&format!("/api/apps?volume={asked}"));
    assert_eq!(reply.status, 409);
    assert!(reply
        .error()
        .starts_with("Cobalt is not installed on the reader"));
    let body = json!({ "volume": bare.to_string_lossy(), "ids": ["almanac"] }).to_string();
    assert_eq!(page.post("/api/apps/install", &body).status, 409);
}

#[test]
fn the_store_is_whole_with_no_reader_and_no_network_and_asks_nothing_of_either() {
    let (running, desk) = running("store");
    let page = running.open();
    desk.offline
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let reply = page.get("/api/store");

    assert_eq!(reply.status, 200, "{}", reply.body);
    let store = reply.json();
    assert_eq!(
        store["groups"],
        json!([
            { "id": "reading", "title": "Reading and listening", "apps": ["almanac"] },
            { "id": "everyday", "title": "Everyday tools", "apps": ["tide-table"] },
        ])
    );
    assert_eq!(store["apps"]["almanac"]["title"], "Almanac");
    assert_eq!(
        store["apps"]["almanac"]["shots"][1]["name"],
        "almanac/moon.png"
    );
    assert!(desk.fetched.lock().expect("fetched").is_empty());
    // The Mac app is answered the same.
    assert_eq!(running.app("GET", "/api/store", "").json(), store);
}

#[test]
fn a_picture_is_fetched_by_this_server_from_the_published_site_and_served_as_an_image() {
    let (running, desk) = running("shot");
    let page = running.open();
    let moon = picture(1072, 1448, 2);

    let reply = page.get("/api/shot?name=almanac%2Fmoon.png");

    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.header("content-type"), Some("image/png"));
    assert_eq!(reply.header("x-content-type-options"), Some("nosniff"));
    // The one answer a browser may keep, and only in its own cache.
    assert_eq!(reply.header("cache-control"), Some("private, max-age=3600"));
    assert_eq!(
        page.get("/api/store").header("cache-control"),
        Some("no-store")
    );
    assert_eq!(
        reply.header("content-length"),
        Some(moon.len().to_string().as_str())
    );
    // The one address asked for is the listed name under the published
    // folder, and the copy kept is in the cache folder and nowhere else.
    assert_eq!(
        *desk.fetched.lock().expect("fetched"),
        [picture_address("almanac/moon.png")]
    );
    assert_eq!(
        fs::read(desk.root.join("cache/almanac_moon.png")).expect("kept"),
        moon
    );

    // Asked for again with the network gone, by either front end, it comes
    // from this computer.
    desk.offline
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(page.get("/api/shot?name=almanac/moon.png").status, 200);
    assert_eq!(
        running
            .app("GET", "/api/shot?name=almanac/moon.png", "")
            .status,
        200
    );
    assert_eq!(desk.fetched.lock().expect("fetched").len(), 1);

    // One that was never fetched cannot be, and says which kind of failure
    // that is so a front end can draw the frame empty.
    let reply = page.get("/api/shot?name=almanac.png");
    assert_eq!((reply.status, reply.kind().as_str()), (502, "unreachable"));
    assert!(!desk.root.join("cache/almanac.png").exists());
}

#[test]
fn a_picture_is_only_ever_one_the_store_lists_by_exactly_that_name() {
    let (running, desk) = running("shot-names");
    let page = running.open();
    // Published, so that only the lookup stands between these and a fetch.
    for name in ["secret.png", "almanac/sun.png"] {
        desk.pictures
            .lock()
            .expect("pictures")
            .insert(picture_address(name), picture(10, 10, 0));
    }
    let before = Desk::listing(&desk.root);

    for name in [
        "secret.png",
        "almanac/sun.png",
        "almanac/../almanac.png",
        "../almanac.png",
        "..%2F..%2F..%2Fetc%2Fpasswd",
        "%2Fetc%2Fpasswd",
        "ALMANAC.PNG",
        "almanac.png%00",
        "almanac.png%3Fx",
        "https:%2F%2Fexample.org%2Falmanac.png",
        "almanac_moon.png",
        "",
    ] {
        let reply = page.get(&format!("/api/shot?name={name}"));
        assert_eq!(
            (reply.status, reply.kind().as_str()),
            (404, "not_found"),
            "{name}"
        );
    }
    assert_eq!(page.get("/api/shot").status, 404);
    assert!(desk.fetched.lock().expect("fetched").is_empty());
    assert_eq!(Desk::listing(&desk.root), before);
}

/// Records that Cobalt was installed on the reader with `serial` from this
/// desk's computer, as setup does when it finishes.
fn set_up(desk: &Desk, serial: &str) {
    let path = desk.root.join("config/setup-steps");
    let mut done = crate::steps::Steps::load(&path).expect("steps");
    done.complete(crate::steps::SETUP, serial, 1_800_000_000);
    done.save(&path).expect("save steps");
}

/// Saves the reader with `serial` on this desk's computer under `name`.
fn save(desk: &Desk, serial: &str, name: &str) {
    let path = desk.root.join("config/readers");
    let mut store = readers::Store::load(&path).expect("store");
    store.name(serial, "192.168.1.23", name).expect("a name");
    store.save(&path).expect("save store");
}

#[test]
fn the_state_says_which_readers_are_saved_and_whether_one_is_still_to_be_found() {
    let (running, desk) = running("arrival-state");
    let page = running.open();
    let volume = desk.plug("clara", CLARA_BW, Some("0.3.37"));

    let state = page.get("/api/state").json();
    assert_eq!(state["saved"], json!([]));
    assert_eq!(state["awaiting"], false);
    assert_eq!(state["computer"]["network"], true);
    assert_eq!(state["readers"][0]["saved_as"], Value::Null);
    assert_eq!(state["readers"][0]["menu_corner"], "bottom right");

    // Installed from here and unplugged: it is being waited for.
    set_up(&desk, "N365410043013");
    assert_eq!(page.get("/api/state").json()["awaiting"], true);

    // Found and saved: it is named wherever it appears, and by name only.
    save(&desk, "N365410043013", "study");
    save(&desk, "N418000000000", "kitchen");
    let reply = page.get("/api/state");
    let state = reply.json();
    assert_eq!(state["awaiting"], false);
    assert_eq!(state["readers"][0]["saved_as"], "study");
    assert_eq!(
        state["saved"],
        json!([
            { "name": "study", "volume": volume.to_string_lossy() },
            { "name": "kitchen", "volume": null },
        ])
    );
    assert!(!reply.body.contains("N365410043013"));
    assert!(!reply.body.contains("N418000000000"));
}

// The stand-in for the kobo command is a shell script.
#[cfg(unix)]
#[test]
fn looking_again_runs_the_search_for_the_reader_that_is_waiting_and_for_no_other() {
    let (running, desk) = running("find");
    let page = running.open();

    // Nothing was installed from here, so there is nothing to look for.
    let reply = page.post("/api/reader/find", "{}");
    assert_eq!((reply.status, reply.kind().as_str()), (409, "refused"));
    assert!(desk.commands().is_empty());

    set_up(&desk, "N365410043013");
    // Whatever the request says, the command is the same fixed words.
    let reply = page.post(
        "/api/reader/find",
        r#"{"serial":"N000","volume":"/etc","name":"--device 10.0.0.1"}"#,
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let id = reply.json()["job"].as_u64().expect("a job");
    let report = page.finished(id);
    assert_eq!(desk.commands(), ["ui --find-reader"]);
    assert_eq!(report["title"], "Looking for the reader");
    // The job says where it has got to, in its report and in the state.
    assert!(report["setup"]["stage"].is_string(), "{report}");
    assert_eq!(report["setup"]["limit"], 300);
    let state = page.get("/api/state").json();
    assert_eq!(state["jobs"][0]["setup"]["stage"], report["setup"]["stage"]);
}

// The stand-in for the kobo command is a shell script.
#[cfg(unix)]
#[test]
fn an_install_says_where_it_has_got_to_and_other_jobs_say_nothing_of_the_kind() {
    let (running, desk) = running("stages");
    let page = running.open();
    let volume = desk.plug("clara", CLARA_BW, None);

    let reply = page.post("/api/reader/install", &volume_body(&volume));
    let install = page.finished(reply.json()["job"].as_u64().expect("a job"));
    // The stand-in command prints none of setup's lines and exits cleanly.
    assert_eq!(install["setup"]["stage"], "writing");
    assert_eq!(install["setup"]["saved_as"], Value::Null);

    fs::create_dir_all(volume.join(".adds/cobalt")).expect("installed");
    fs::write(volume.join(".adds/cobalt/VERSION"), "0.3.37\n").expect("version");
    let reply = page.post("/api/reader/remove", &volume_body(&volume));
    let removal = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert!(removal.get("setup").is_none(), "{removal}");
}

/// The window asks where the saved readers are and is told each one's
/// address now, the one it moved from, and its battery, or that it is on
/// the cable, or that it was not found, beside the saved list, and never a
/// serial.
#[test]
fn saved_readers_are_looked_for_on_wifi_by_name() {
    let (mut machine, desk) = make_desk("find-saved");
    machine.locate = Box::new(|| {
        vec![
            crate::readers::Located {
                nickname: "kobo".into(),
                via_tailscale: false,
                address: Some("192.168.1.23".into()),
                moved_from: Some("192.168.1.11".into()),
                battery: Some(crate::connect::Battery {
                    percent: 64,
                    charging: false,
                }),
            },
            crate::readers::Located {
                nickname: "kitchen".into(),
                via_tailscale: false,
                address: None,
                moved_from: None,
                battery: None,
            },
            crate::readers::Located {
                nickname: "desk".into(),
                via_tailscale: false,
                address: Some("usb-desk".into()),
                moved_from: None,
                battery: None,
            },
        ]
    });
    let running = Running::start(machine, Limits::default(), quick());
    let page = running.open();
    save(&desk, "N365410043013", "kobo");
    save(&desk, "N418000000000", "kitchen");
    let reply = page.post("/api/readers/find", "{}");
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        reply.json()["found"],
        json!([
            {
                "name": "kobo", "address": "192.168.1.23", "via": "wifi",
                "moved_from": "192.168.1.11",
                "battery": { "percent": 64, "charging": false },
            },
            {
                "name": "kitchen", "address": null, "via": null, "moved_from": null,
                "battery": null,
            },
            {
                "name": "desk", "address": "cable", "via": "cable", "moved_from": null,
                "battery": null,
            },
        ])
    );
    assert_eq!(
        reply.json()["saved"],
        json!([
            { "name": "kobo", "volume": null },
            { "name": "kitchen", "volume": null },
        ])
    );
    assert!(!reply.body.contains("N365"), "{}", reply.body);
}

#[test]
fn a_saved_reader_is_renamed_and_forgotten_by_the_name_it_has() {
    let (running, desk) = running("names");
    let page = running.open();
    save(&desk, "N365410043013", "kobo");
    save(&desk, "N418000000000", "kitchen");
    let rename = |name: &str, to: &str| {
        page.post(
            "/api/readers/rename",
            &json!({ "name": name, "to": to }).to_string(),
        )
    };

    let reply = rename("kobo", "Mum's Kobo");
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        reply.json()["saved"],
        json!([
            { "name": "Mum's Kobo", "volume": null },
            { "name": "kitchen", "volume": null },
        ])
    );
    for (reply, status, kind) in [
        (rename("Mum's Kobo", "kitchen"), 409, "refused"),
        (rename("attic", "loft"), 404, "not_found"),
        (rename("kitchen", "--reader"), 400, "bad_request"),
        (rename("kitchen", "two\nlines"), 400, "bad_request"),
        (rename("kitchen", "192.168.1.5"), 400, "bad_request"),
        (rename("kitchen", ""), 400, "bad_request"),
        (
            page.post("/api/readers/rename", r#"{"name":"kitchen"}"#),
            400,
            "bad_request",
        ),
        (page.post("/api/readers/forget", "{}"), 400, "bad_request"),
        (
            page.post("/api/readers/forget", r#"{"name":"attic"}"#),
            404,
            "not_found",
        ),
    ] {
        assert_eq!(
            (reply.status, reply.kind().as_str()),
            (status, kind),
            "{}",
            reply.body
        );
    }

    let reply = page.post("/api/readers/forget", r#"{"name":"kitchen"}"#);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        reply.json()["saved"],
        json!([{ "name": "Mum's Kobo", "volume": null }])
    );
    // The store on disk is what the commands read, and it agrees.
    let store = readers::Store::load(&desk.root.join("config/readers")).expect("store");
    assert_eq!(store.readers.len(), 1);
    assert_eq!(store.readers[0].serial, "N365410043013");
}

#[test]
fn what_the_bus_and_the_system_say_about_readers_that_are_not_mounted_is_passed_on() {
    let (running, desk) = running("surroundings");
    let page = running.open();
    desk.plug("reader", CLARA_BW, None);
    // Two Kobos on the bus and one mounted: the other is waiting for
    // Connect. One drive the system is keeping from us.
    *desk.attached.lock().expect("attached") = Some(2);
    desk.blocked
        .lock()
        .expect("blocked")
        .push(PathBuf::from("/Volumes/KOBOeReader 1"));
    let state = page.get("/api/state").json();
    assert_eq!(state["attached"], 2);
    assert_eq!(state["readers"].as_array().expect("readers").len(), 1);
    assert_eq!(state["blocked"], json!(["/Volumes/KOBOeReader 1"]));
}

#[test]
fn every_refusal_says_what_kind_it_is() {
    let (running, desk) = running("kinds");
    let page = running.open();
    let bare = desk.plug("bare", CLARA_BW, None);
    let five = desk.plug("five", FIRMWARE_FIVE, None);
    let with = desk.plug("with", CLARA_BW, Some("0.3.37"));
    let volume = |path: &Path| {
        json!({ "volume": path.to_string_lossy(), "ids": ["almanac"], "id": "almanac" }).to_string()
    };
    let gone =
        json!({ "volume": "/Volumes/Unplugged", "ids": ["almanac"], "id": "almanac" }).to_string();

    let cases = [
        (page.post("/api/reader/install", &gone), 404, "gone"),
        (
            page.post("/api/reader/install", &volume(&five)),
            409,
            "refused",
        ),
        (
            page.post("/api/apps/catalog", &volume(&bare)),
            409,
            "no_cobalt",
        ),
        (
            page.post("/api/apps/remove", &volume(&with)),
            404,
            "not_found",
        ),
        (page.post("/api/reader/eject", "{}"), 400, "bad_request"),
        (
            page.post("/api/reader/eject", "not json"),
            400,
            "bad_request",
        ),
        (page.get("/api/job?id=99"), 404, "not_found"),
        (page.get("/api/nothing"), 404, "not_found"),
        (page.get("/api/reader/eject"), 405, "bad_request"),
        (
            page.post_bytes("/api/send/file?name=notes.xyz", b"?"),
            422,
            "unsupported_file",
        ),
        (
            page.post("/api/send/start", r#"{"upload":999}"#),
            404,
            "not_found",
        ),
        (
            page.post("/api/send/address", r#"{"url":"nope"}"#),
            400,
            "bad_request",
        ),
        (
            running.send(&format!(
                "GET /api/state HTTP/1.1\r\nHost: {}\r\n\r\n",
                running.host()
            )),
            401,
            "session",
        ),
        (
            running.send("GET /api/state HTTP/1.1\r\nHost: attacker.example\r\n\r\n"),
            403,
            "session",
        ),
    ];
    for (reply, status, kind) in &cases {
        assert_eq!(
            (reply.status, reply.kind().as_str()),
            (*status, *kind),
            "{}",
            reply.body
        );
        assert!(!reply.error().is_empty());
    }
}

#[test]
fn a_catalog_out_of_reach_an_altered_one_and_a_busy_reader_are_each_their_own_kind() {
    let (running, desk) = running("kinds-store");
    let page = running.open();
    let with = desk.plug("with", CLARA_BW, Some("0.3.37"));
    let body = volume_body(&with);

    desk.offline
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let unreachable = page.post("/api/apps/catalog", &body);
    assert_eq!(
        (unreachable.status, unreachable.kind().as_str()),
        (502, "unreachable")
    );
    assert!(unreachable.error().contains("could not be reached"));
    desk.offline
        .store(false, std::sync::atomic::Ordering::SeqCst);
    desk.tampered
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let altered = page.post("/api/apps/catalog", &body);
    assert_eq!(
        (altered.status, altered.kind().as_str()),
        (502, "integrity")
    );
    assert!(altered.error().contains("Nothing was changed"));
    assert!(
        !with.join(".adds/cobalt/store").join("catalog").exists(),
        "an altered catalog is not kept"
    );

    let (release, held) = std::sync::mpsc::channel::<()>();
    running
        .shared
        .jobs
        .start(
            Kind::Reader,
            "Updating Cobalt",
            None,
            move |_| {
                let _ = held.recv();
                Finish {
                    ok: true,
                    code: None,
                }
            },
            || {},
        )
        .expect("started");
    let busy = page.post("/api/reader/remove", &body);
    assert_eq!((busy.status, busy.kind().as_str()), (409, "busy"));
    release.send(()).expect("let the job end");
}

#[test]
fn nothing_is_started_on_a_card_that_is_mounted_read_only() {
    let (running, desk) = running("read-only");
    let page = running.open();
    let volume = desk.plug("reader", CLARA_BW, Some("0.3.37"));
    desk.room.lock().expect("room").writable = Some(false);
    let state = page.get("/api/state").json();
    assert_eq!(state["readers"][0]["writable"], false);
    let body = json!({ "volume": volume.to_string_lossy(), "ids": ["almanac"], "id": "almanac" })
        .to_string();
    for path in [
        "/api/reader/install",
        "/api/reader/remove",
        "/api/apps/catalog",
        "/api/apps/install",
        "/api/apps/remove",
    ] {
        let reply = page.post(path, &body);
        assert_eq!(
            (reply.status, reply.kind().as_str()),
            (409, "read_only"),
            "{path}"
        );
        assert!(reply.error().contains("mounted read-only"));
    }
    assert!(desk.commands().is_empty());
    assert!(desk.fetched.lock().expect("fetched").is_empty());
    assert!(running.shared.jobs.summaries().is_empty());
    // Reading what is on it is still answered, and so is ejecting it,
    // which is the way out.
    let asked = query_value(&volume.to_string_lossy());
    assert_eq!(page.get(&format!("/api/apps?volume={asked}")).status, 200);
    assert_eq!(page.post("/api/reader/eject", &body).status, 200);
    // A system that cannot say whether the card takes writes is not
    // treated as one that says it does not.
    desk.room.lock().expect("room").writable = None;
    assert_eq!(page.post("/api/apps/catalog", &body).status, 200);
}

#[test]
fn an_app_is_listed_with_its_size_and_is_not_installed_where_it_does_not_fit() {
    let (running, desk) = running("fits");
    let page = running.open();
    let volume = desk.plug("reader", CLARA_BW, Some("0.3.37"));
    let body = volume_body(&volume);
    let asked = query_value(&volume.to_string_lossy());

    // Before any catalog has been fetched for this reader nothing is known
    // about sizes, and nothing is claimed.
    let catalog = page.post("/api/apps/catalog", &body).json();
    let almanac = &catalog["apps"][0];
    assert_eq!(almanac["bytes"], "almanac 1.0.0 binary".len());
    assert_eq!(almanac["fits"], true);

    desk.room.lock().expect("room").free = Some(100_000);
    let tight = page.post("/api/apps/catalog", &body).json();
    assert_eq!(tight["apps"][0]["fits"], false);
    let reply = page.post(
        "/api/apps/install",
        &json!({ "volume": volume.to_string_lossy(), "ids": ["almanac"] }).to_string(),
    );
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["ok"], false);
    assert_eq!(report["volume"], volume.to_string_lossy().as_ref());
    assert!(report["text"]
        .as_str()
        .expect("text")
        .contains("Almanac needs 0.0 MB and the reader has 0.1 MB free. Remove something from the reader and try again."));
    assert_eq!(
        page.get(&format!("/api/apps?volume={asked}")).json()["apps"],
        json!([])
    );

    // A system that cannot say how much is free leaves the question open.
    desk.room.lock().expect("room").free = None;
    let unknown = page.post("/api/apps/catalog", &body).json();
    assert_eq!(unknown["apps"][0]["fits"], Value::Null);
    assert_eq!(unknown["apps"][0]["bytes"], "almanac 1.0.0 binary".len());
}

#[test]
fn the_apps_on_a_reader_are_left_alone_while_something_is_writing_to_it() {
    let (running, desk) = running("apps-busy");
    let page = running.open();
    let volume = desk.plug("reader", CLARA_BW, Some("0.3.37"));
    let (release, held) = std::sync::mpsc::channel::<()>();
    running
        .shared
        .jobs
        .start(
            Kind::Reader,
            "Updating Cobalt",
            None,
            move |_| {
                let _ = held.recv();
                Finish {
                    ok: true,
                    code: None,
                }
            },
            || {},
        )
        .expect("started");
    let asked = query_value(&volume.to_string_lossy());
    let body = json!({
        "volume": volume.to_string_lossy(),
        "ids": ["almanac"],
        "id": "almanac",
    })
    .to_string();
    let listing = page.get(&format!("/api/apps?volume={asked}"));
    assert_eq!(listing.status, 409);
    assert_eq!(
        listing.error(),
        "Updating Cobalt has not finished yet. Wait for it, then try again."
    );
    for path in [
        "/api/apps/catalog",
        "/api/apps/install",
        "/api/apps/remove",
        "/api/reader/install",
        "/api/reader/remove",
        "/api/reader/eject",
    ] {
        assert_eq!(page.post(path, &body).status, 409, "{path}");
    }
    assert!(desk.fetched.lock().expect("fetched").is_empty());
    assert!(desk.ejected.lock().expect("ejected").is_empty());
    // The state is still answered: it reads two small files and no store.
    assert_eq!(page.get("/api/state").status, 200);
    release.send(()).expect("let the job end");
}

/// The folder a browser keeps its profiles in on this system, under a home.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn chrome_profiles(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Google/Chrome")
    } else {
        home.join(".config/google-chrome")
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn each_browser_found_is_listed_with_the_one_step_it_still_needs() {
    let (running, desk) = running("browsers");
    let page = running.open();
    let none = page.get("/api/browsers").json();
    let found: Vec<&str> = none["browsers"]
        .as_array()
        .expect("browsers")
        .iter()
        .filter_map(|browser| browser["id"].as_str())
        .collect();
    // Safari is found by its application, not by anything under the home.
    assert!(found.iter().all(|id| *id == "safari"), "{found:?}");

    std::fs::create_dir_all(chrome_profiles(&desk.root.join("home"))).expect("profiles");
    let listed = page.get("/api/browsers").json();
    let chrome = listed["browsers"]
        .as_array()
        .expect("browsers")
        .iter()
        .find(|browser| browser["id"] == "chrome")
        .expect("Chrome is found")
        .clone();
    assert_eq!(chrome["title"], "Chrome");
    assert_eq!(chrome["set_up"], false);
    let step = chrome["step"].as_str().expect("a step");
    assert!(step.starts_with("Chrome: open chrome://extensions, turn on Developer mode"));
    assert!(step.contains("config/clip/extension"));

    // Set up is told from the file the browser reads, where setup puts it.
    let manifest = clip_install::registration(
        Browser::Chrome,
        Os::current(),
        &desk.root.join("home"),
        &desk.root.join("config"),
    );
    let Some(Registration::File(manifest)) = manifest else {
        panic!("Chrome reads a file on this system");
    };
    std::fs::create_dir_all(manifest.parent().expect("folder")).expect("folder");
    std::fs::write(&manifest, b"{}").expect("manifest");
    let listed = page.get("/api/browsers").json();
    let chrome = listed["browsers"]
        .as_array()
        .expect("browsers")
        .iter()
        .find(|browser| browser["id"] == "chrome")
        .expect("Chrome")
        .clone();
    assert_eq!(chrome["set_up"], true);
    assert_eq!(chrome["contacted"], false);

    // The extension reaching the host is the step taken in the browser.
    clip_install::record_contact(
        &desk.root.join("config"),
        &[format!("chrome-extension://{}/", clip_install::CHROMIUM_ID)],
        Some(Browser::Chrome),
    )
    .expect("a mark");
    let listed = page.get("/api/browsers").json();
    let chrome = listed["browsers"]
        .as_array()
        .expect("browsers")
        .iter()
        .find(|browser| browser["id"] == "chrome")
        .expect("Chrome")
        .clone();
    assert_eq!(chrome["contacted"], true);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn setting_up_a_browser_runs_clip_install_for_that_browser_and_no_other_word() {
    let (running, desk) = running("browsers-setup");
    let page = running.open();
    std::fs::create_dir_all(chrome_profiles(&desk.root.join("home"))).expect("profiles");

    let reply = page.post("/api/browsers/setup", r#"{"browser":"chrome"}"#);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let answer = reply.json();
    assert!(answer["said"]
        .as_str()
        .expect("what the command said")
        .contains("ran: clip install --browser chrome"));
    assert!(answer["browsers"].is_array());
    let reply = page.post("/api/browsers/remove", r#"{"browser":"chrome"}"#);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        desk.commands(),
        [
            "clip install --browser chrome",
            "clip uninstall --browser chrome"
        ]
    );

    // A browser that is not here, a name that is not a browser, and a name
    // dressed as an option are all refused before anything is run.
    for browser in ["firefox", "netscape", "--all", "chrome --all", ""] {
        let body = json!({ "browser": browser }).to_string();
        assert_eq!(
            page.post("/api/browsers/setup", &body).status,
            400,
            "{browser}"
        );
        assert_eq!(
            page.post("/api/browsers/remove", &body).status,
            400,
            "{browser}"
        );
    }
    assert_eq!(desk.commands().len(), 2);

    // A command that fails is answered with which browser it was and what
    // the command said, without the command's own name in front of it.
    std::fs::write(desk.root.join("kobo.status"), "1").expect("status");
    let reply = page.post("/api/browsers/setup", r#"{"browser":"chrome"}"#);
    assert_eq!(reply.status, 500);
    assert_eq!(
        reply.error(),
        "Send to Kobo could not be added to Chrome. Said on the error stream."
    );
}

#[test]
fn a_received_file_is_kept_under_a_safe_name_and_matched_to_the_app_that_opens_it() {
    let (running, desk) = running("receive");
    let page = running.open();
    let comic = page
        .post_bytes("/api/send/file?name=Winter+Vol.+1.cbz", b"comic bytes")
        .json();
    assert_eq!(comic["name"], "Winter Vol. 1.cbz");
    assert_eq!(comic["bytes"], 11);
    assert_eq!(comic["app"]["name"], "panels");
    assert_eq!(comic["app"]["title"], "Panels");
    assert_eq!(comic["app"]["replaces"], "comic");
    assert_eq!(comic["choices"], Value::Null);

    // A PDF is a score, a pattern or a document to read, so the page is
    // given the choice. Books takes it as a document since kobo send learned
    // to send books.
    let pdf = page
        .post_bytes("/api/send/file?name=Sonata.pdf", b"%PDF-1.4")
        .json();
    assert_eq!(pdf["app"], Value::Null);
    let names: Vec<&str> = pdf["choices"]
        .as_array()
        .expect("choices")
        .iter()
        .filter_map(|choice| choice["name"].as_str())
        .collect();
    assert_eq!(names, ["musicstand", "needles", "books"]);
    assert!(pdf["choices"][0]["purpose"].is_string());
    assert_eq!(pdf["choices"][0]["replaces"], Value::Null);

    for (name, replaces) in [
        ("study.apkg", Value::Null),
        ("all.COLPKG", json!("collection of decks")),
        ("collection.apkg", json!("collection of decks")),
    ] {
        let reply = page.post_bytes(&format!("/api/send/file?name={name}"), b"deck");
        assert_eq!(reply.json()["app"]["name"], "flashcards");
        assert_eq!(reply.json()["app"]["replaces"], replaces);
    }

    // A name that tries to leave its folder, hide, or pass as an option
    // arrives as a plain file name in the folder made for it.
    let scratch = desk.root.join("scratch");
    for (offered, kept) in [
        ("..%2F..%2F..%2Fetc%2Fnotes.md", "notes.md"),
        ("C%3A%5CUsers%5Cme%5Cnotes.md", "notes.md"),
        ("--replace.md", "replace.md"),
        (".hidden.md", "hidden.md"),
        ("a%00b%0Ac.md", "a_b_c.md"),
    ] {
        let reply = page.post_bytes(&format!("/api/send/file?name={offered}"), b"# note");
        assert_eq!(reply.status, 200, "{offered}: {}", reply.body);
        assert_eq!(reply.json()["name"], kept, "{offered}");
    }
    for entry in Desk::listing(&desk.root) {
        if entry.contains("notes.md") || entry.contains("replace.md") {
            assert!(entry.starts_with(&scratch.display().to_string()), "{entry}");
        }
    }

    // A kind of file no app opens is refused in the command's own words and
    // not kept.
    let unknown = page.post_bytes("/api/send/file?name=notes.xyz", b"?");
    assert_eq!(unknown.status, 422);
    assert!(unknown
        .error()
        .starts_with("No app opens this kind of file."));
    assert!(!Desk::listing(&scratch)
        .iter()
        .any(|entry| entry.contains("notes.xyz")));

    // Only the newest few are kept; the oldest were deleted as more came.
    let folders: Vec<String> = std::fs::read_dir(&scratch)
        .expect("scratch")
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    assert_eq!(folders.len(), MOST_UPLOADS, "{folders:?}");
    let waiting = running.shared.machine.uploads.lock().expect("uploads");
    assert_eq!(waiting.waiting.len(), MOST_UPLOADS);
    assert!(waiting
        .waiting
        .iter()
        .all(|upload| Path::new(&upload.name).extension() == Some("md".as_ref())));
    assert!(!Desk::listing(&scratch)
        .iter()
        .any(|entry| entry.contains("Winter") || entry.contains("Sonata")));
}

#[cfg(unix)]
#[test]
fn a_received_file_is_sent_by_name_from_its_own_folder_and_then_deleted() {
    let (running, desk) = running("send");
    let page = running.open();
    std::fs::write(
        desk.root.join("config/readers"),
        "reader = clara\nserial = N365410043013\naddress = 192.168.1.20\npaired = yes\n",
    )
    .expect("saved readers");
    let upload = page
        .post_bytes("/api/send/file?name=Winter.cbz", b"comic bytes")
        .json()["upload"]
        .as_u64()
        .expect("an upload");
    let scratch = desk.root.join("scratch");
    assert!(Desk::listing(&scratch)
        .iter()
        .any(|entry| entry.ends_with("Winter.cbz 11")));

    let body = json!({ "upload": upload, "to": "panels", "replace": true, "reader": "clara" });
    let reply = page.post("/api/send/start", &body.to_string());
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Sending Winter.cbz");
    assert_eq!(report["kind"], "send");
    let said = report["text"].as_str().expect("text");
    assert!(said.contains("ran: send Winter.cbz --to panels --replace --reader clara"));
    // The command ran where the file was, so the file was beside it.
    assert!(said.contains("beside: Winter.cbz"));
    assert!(
        !Desk::listing(&scratch)
            .iter()
            .any(|entry| entry.contains("Winter")),
        "the file is deleted once it has been sent"
    );
    // It was the page's to send once.
    assert_eq!(page.post("/api/send/start", &body.to_string()).status, 404);

    // With nothing chosen, nothing is added to the line.
    let upload = page
        .post_bytes("/api/send/file?name=note.md", b"# note")
        .json()["upload"]
        .clone();
    let reply = page.post("/api/send/start", &json!({ "upload": upload }).to_string());
    page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(desk.commands().last().expect("a run"), "send note.md");
}

#[test]
fn a_send_names_only_an_app_that_takes_files_and_a_reader_that_was_saved() {
    let (running, desk) = running("send-refused");
    let page = running.open();
    let upload = page
        .post_bytes("/api/send/file?name=note.md", b"# note")
        .json()["upload"]
        .clone();
    for body in [
        json!({ "upload": upload, "to": "--replace" }),
        json!({ "upload": upload, "to": "terminal" }),
        json!({ "upload": upload, "reader": "nobody" }),
        json!({ "upload": upload, "reader": "--device" }),
    ] {
        let reply = page.post("/api/send/start", &body.to_string());
        assert_eq!(reply.status, 400, "{body}");
    }
    assert_eq!(
        page.post("/api/send/start", &json!({ "upload": 999 }).to_string())
            .status,
        404
    );
    assert!(desk.commands().is_empty());
    // The refusals did not use the file up.
    assert!(Desk::listing(&desk.root.join("scratch"))
        .iter()
        .any(|entry| entry.ends_with("note.md 6")));
}

#[cfg(unix)]
#[test]
fn a_web_address_is_sent_with_clip_and_anything_that_is_not_one_is_refused() {
    let (running, desk) = running("address");
    let page = running.open();
    for address in [
        "",
        "example.org/article",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "--out=/tmp/x",
        "-https://example.org",
        "https://",
        "https://example.org/a b",
        "https://example.org/a\nsync",
        "ftp://example.org/file",
    ] {
        let reply = page.post("/api/send/address", &json!({ "url": address }).to_string());
        assert_eq!(reply.status, 400, "{address:?}");
    }
    assert_eq!(page.post("/api/send/address", "{}").status, 400);
    assert!(desk.commands().is_empty());

    let body = json!({ "url": "  https://example.org/a?b=c&d=e#f  " }).to_string();
    let reply = page.post("/api/send/address", &body);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Sending an article");
    assert_eq!(desk.commands(), ["clip https://example.org/a?b=c&d=e#f"]);

    let reply = page.post("/api/send/queue", "{}");
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Sending what is waiting");
    assert_eq!(desk.commands().last().expect("a run"), "queue send");
}

/// The Send place shows what was sent and what could not be, newest first,
/// with the page each came from, so a send from a browser that landed at once
/// or never landed is still accounted for.
#[test]
fn the_send_place_shows_what_was_sent_and_what_failed() {
    use crate::sent_history::{record, Entry, Outcome};
    let (running, desk) = running("history");
    let page = running.open();
    assert_eq!(page.get("/api/send").json()["history"], json!([]));

    let queue = desk.root.join("config/clip/queue");
    let mut sent = Entry::now("Tides", "article", Outcome::Sent);
    sent.url = Some("https://example.org/tides".into());
    sent.site = Some("example.org".into());
    record(&queue, &sent);
    let mut failed = Entry::now("https://example.org/app", "article", Outcome::Failed);
    failed.url = Some("https://example.org/app".into());
    failed.note = Some("No article was found on this page.".into());
    record(&queue, &failed);

    let history = page.get("/api/send").json()["history"].clone();
    assert_eq!(history.as_array().map(Vec::len), Some(2));
    assert_eq!(history[0]["outcome"], "failed");
    assert_eq!(history[0]["note"], "No article was found on this page.");
    assert_eq!(history[1]["title"], "Tides");
    assert_eq!(history[1]["url"], "https://example.org/tides");
    assert_eq!(history[1]["outcome"], "sent");
    // Nothing in the history is taken for something waiting.
    assert_eq!(page.get("/api/send").json()["waiting"], json!([]));
}

#[test]
fn the_send_place_lists_the_saved_readers_and_what_is_waiting_for_one() {
    let (running, desk) = running("sending");
    let page = running.open();
    let empty = page.get("/api/send").json();
    assert_eq!(empty["readers"], json!([]));
    assert_eq!(empty["waiting"], json!([]));

    std::fs::write(
        desk.root.join("config/readers"),
        "reader = clara\nserial = N365410043013\naddress = 192.168.1.20\npaired = yes\n",
    )
    .expect("saved readers");
    let queue = desk.root.join("config/clip/queue");
    std::fs::create_dir_all(&queue).expect("queue");
    std::fs::write(
        queue.join("1-1-1.json"),
        r#"{"title":"On Paper","file_name":"on-paper.epub","site":"example.org"}"#,
    )
    .expect("record");
    std::fs::write(queue.join("1-1-1.epub"), b"book").expect("book");
    let reply = page.get("/api/send");
    assert!(!reply.body.contains("N365410043013"));
    assert!(!reply.body.contains("192.168.1.20"));
    let listed = reply.json();
    assert_eq!(
        listed["readers"],
        json!([{ "name": "clara", "paired": true }])
    );
    assert_eq!(
        listed["waiting"],
        json!([{
            "number": 1,
            "id": "1-1-1",
            "title": "On Paper",
            "file": "on-paper.epub",
            "kind": "article",
            "bytes": 4,
            "site": "example.org",
            "reader": null,
            "since": 0,
        }])
    );
    assert_eq!(listed["reached"], json!(null));
}

/// A book in the queue for the reader with `serial`, as `kobo send` leaves
/// one, and the id it waits under.
fn keep_a_book(desk: &Desk, id: &str, name: &str, serial: &str) {
    let queue = desk.root.join("config/clip/queue");
    std::fs::create_dir_all(&queue).expect("queue");
    std::fs::write(queue.join(format!("{id}.book")), b"a whole novel").expect("book");
    std::fs::write(
        queue.join(format!("{id}.json")),
        json!({ "title": name, "file_name": format!("{name}.epub"), "kind": "book", "reader": serial })
            .to_string(),
    )
    .expect("record");
}

#[test]
fn a_waiting_book_is_listed_with_the_name_of_the_reader_it_is_for_and_never_its_serial() {
    let (running, desk) = running("waiting-book");
    let page = running.open();
    std::fs::write(
        desk.root.join("config/readers"),
        "reader = study\nserial = N365410043013\naddress = 192.168.1.20\npaired = yes\n",
    )
    .expect("saved readers");
    keep_a_book(&desk, "1700000000000-1-0", "Middlemarch", "N365410043013");
    std::fs::create_dir_all(desk.root.join("config/clip")).expect("clip");
    std::fs::write(
        desk.root.join("config/clip/watch"),
        "pid = 7\nlooked = 1700000100\nreached = 1700000050\nreader = study\n",
    )
    .expect("what the watcher saw");
    let reply = page.get("/api/send");
    assert!(!reply.body.contains("N365410043013"));
    let listed = reply.json();
    assert_eq!(
        listed["waiting"],
        json!([{
            "number": 1,
            "id": "1700000000000-1-0",
            "title": "Middlemarch",
            "file": "Middlemarch.epub",
            "kind": "book",
            "bytes": 13,
            "site": null,
            "reader": "study",
            "since": 1_700_000_000,
        }])
    );
    assert_eq!(
        listed["reached"],
        json!({ "reader": "study", "at": 1_700_000_050 })
    );
}

#[test]
fn one_waiting_thing_is_removed_by_the_id_the_list_gave_and_nothing_else_is_touched() {
    let (running, desk) = running("forget-waiting");
    let page = running.open();
    keep_a_book(&desk, "1-1-0", "Kept", "N1");
    keep_a_book(&desk, "2-1-0", "Sent by mistake", "N1");
    for body in ["{}", r#"{"id": 7}"#] {
        assert_eq!(page.post("/api/send/forget", body).status, 400, "{body}");
    }
    // A name that is not in the queue is not a file to go looking for.
    for id in ["../readers", "2-1-0.json", "nothing"] {
        let reply = page.post("/api/send/forget", &json!({ "id": id }).to_string());
        assert_eq!(reply.status, 200, "{id}");
        assert_eq!(reply.json()["waiting"].as_array().map(Vec::len), Some(2));
    }

    let reply = page.post("/api/send/forget", &json!({ "id": "2-1-0" }).to_string());
    assert_eq!(reply.status, 200, "{}", reply.body);
    let left = reply.json();
    assert_eq!(left["waiting"].as_array().map(Vec::len), Some(1));
    assert_eq!(left["waiting"][0]["title"], "Kept");
    let queue = desk.root.join("config/clip/queue");
    assert!(!queue.join("2-1-0.book").exists());
    assert!(queue.join("1-1-0.book").exists());
    assert!(desk.commands().is_empty(), "removing sends nothing");
}

#[test]
fn background_sending_is_turned_on_and_off_and_the_answer_says_which() {
    let (running, _desk) = running("background");
    let page = running.open();
    let before = page.get("/api/send").json();
    assert_eq!(
        before["background"],
        json!({ "supported": true, "on": false, "why": null })
    );
    for body in ["{}", r#"{"on": "yes"}"#] {
        assert_eq!(
            page.post("/api/send/background", body).status,
            400,
            "{body}"
        );
    }
    let on = page.post("/api/send/background", r#"{"on": true}"#);
    assert_eq!(on.status, 200, "{}", on.body);
    assert_eq!(on.json()["background"]["on"], true);
    assert_eq!(page.get("/api/send").json()["background"]["on"], true);
    let off = page.post("/api/send/background", r#"{"on": false}"#);
    assert_eq!(off.json()["background"]["on"], false);
}

fn installed(version: &str, channel: &str, running: bool) -> crate::InstalledHost {
    crate::InstalledHost {
        channel: channel.to_owned(),
        version: version.to_owned(),
        app: Some(PathBuf::from("/hosts/selected/Cobalt.app")),
        running,
    }
}

#[test]
fn the_state_says_which_release_the_installer_has_selected_and_whether_it_is_the_one_running() {
    let (running, desk) = running("selected-host");
    let page = running.open();
    let update = || page.get("/api/state").json()["computer"]["update"].clone();
    // A command built from source has no installation to speak of.
    assert!(update().is_null());

    *desk.host.lock().expect("host") = Some(installed("0.3.48", "stable", true));
    let selected = update();
    assert_eq!(selected["channel"], "stable");
    assert_eq!(selected["installed"], "0.3.48");
    assert_eq!(selected["running"], true);
    assert_eq!(selected["app"], "/hosts/selected/Cobalt.app");

    // Read afresh each time: an update that finishes under a server that
    // is still running is seen at the next question, with no restart.
    *desk.host.lock().expect("host") = Some(installed("0.3.49", "stable", false));
    let superseded = update();
    assert_eq!(superseded["installed"], "0.3.49");
    assert_eq!(superseded["running"], false);
}

#[cfg(unix)]
#[test]
fn this_computer_is_updated_on_the_channel_it_was_installed_from_and_only_by_the_selected_command()
{
    let (running, desk) = running("update");
    let page = running.open();
    // Built from source: there is no installation for an update to replace.
    assert!(page.get("/api/state").json()["computer"]["update"].is_null());
    let reply = page.post("/api/update", "{}");
    assert_eq!((reply.status, reply.kind().as_str()), (409, "refused"));
    assert!(desk.commands().is_empty());

    *desk.host.lock().expect("host") = Some(installed("0.3.48", "beta", true));
    let update = page.get("/api/state").json()["computer"]["update"].clone();
    assert_eq!(update["channel"], "beta");
    assert_eq!(update["installed"], "0.3.48");
    assert_eq!(update["running"], true);
    // A channel named by the page changes nothing: the installation's own
    // is the one the command is given.
    let reply = page.post("/api/update", &json!({ "channel": "stable" }).to_string());
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Updating Cobalt on this computer");
    assert_eq!(report["kind"], "computer");
    assert_eq!(desk.commands(), ["update --channel beta"]);

    // The update has selected another host, and this server is now the old
    // one. Running the updater from it again would be refused by the
    // command, so the window is told what is true before it tries.
    *desk.host.lock().expect("host") = Some(installed("0.3.49", "beta", false));
    let state = page.get("/api/state").json();
    assert_eq!(state["computer"]["update"]["installed"], "0.3.49");
    assert_eq!(state["computer"]["update"]["running"], false);
    assert_eq!(
        state["computer"]["update"]["app"],
        "/hosts/selected/Cobalt.app"
    );
    let reply = page.post("/api/update", "{}");
    assert_eq!((reply.status, reply.kind().as_str()), (409, "refused"));
    assert!(reply.error().contains("0.3.49"), "{}", reply.error());
    assert_eq!(desk.commands().len(), 1);
}

#[cfg(unix)]
#[test]
fn a_saved_reader_is_checked_by_its_name_and_a_computer_with_none_saved_checks_nothing() {
    let (running, desk) = running("check");
    let page = running.open();
    let reply = page.post("/api/reader/check", "{}");
    assert_eq!((reply.status, reply.kind().as_str()), (409, "refused"));

    save(&desk, "N365A1B2C3D4E", "kobo");
    let reply = page.post("/api/reader/check", "{}");
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Checking the reader");
    assert_eq!(report["kind"], "send");
    assert_eq!(desk.commands(), ["wait --reader kobo --timeout 20"]);

    // With two saved there is no one reader to mean, and a name that is not
    // in the store never reaches the command line.
    save(&desk, "N365Z9Y8X7W6V", "study");
    assert_eq!(page.post("/api/reader/check", "{}").status, 400);
    for name in ["attic", "--device", "kobo; sync"] {
        let reply = page.post("/api/reader/check", &json!({ "reader": name }).to_string());
        assert_eq!(reply.status, 400, "{name:?}");
    }
    let reply = page.post(
        "/api/reader/check",
        &json!({ "reader": "study" }).to_string(),
    );
    page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(
        desk.commands().last().expect("a run"),
        "wait --reader study --timeout 20"
    );
    assert_eq!(desk.commands().len(), 2);
}

/// What `kobo session --status` prints about Wi-Fi always on, for the
/// stand-in to print in its place.
#[cfg(unix)]
fn wifi_status(value: &str, supported: &str, pending: &str) -> String {
    format!(
        "wake_lock: \nForceWifiOn_supported: {supported}\nForceWifiOn: {value}\n\
         ForceWifiOn_pending_restart: {pending}\nAutoSleepMinutes_supported: yes\n\
         AutoSleepMinutes: unset\nAutoSleepMinutes_pending_restart: unknown\n"
    )
}

#[cfg(unix)]
#[test]
fn the_wifi_question_is_what_the_session_status_says_and_unset_is_off() {
    let (running, desk) = running("wifi-question");
    let page = running.open();
    // With no reader saved there is nothing to ask, and nothing is run.
    let reply = page.get("/api/reader/wifi");
    assert_eq!((reply.status, reply.kind().as_str()), (404, "not_found"));
    assert!(desk.commands().is_empty());

    save(&desk, "N365A1B2C3D4E", "kobo");
    for (said, on, pending) in [
        (wifi_status("true", "yes", "yes"), json!(true), json!(true)),
        (
            wifi_status("false", "yes", "no"),
            json!(false),
            json!(false),
        ),
        (
            wifi_status("unset", "yes", "unknown"),
            json!(false),
            Value::Null,
        ),
        (String::new(), Value::Null, Value::Null),
    ] {
        std::fs::write(desk.root.join("kobo.stdout"), &said).expect("said");
        let reply = page.get("/api/reader/wifi");
        assert_eq!(reply.status, 200, "{}", reply.body);
        let answer = reply.json();
        assert_eq!(answer["on"], on, "{said}");
        assert_eq!(answer["pending_restart"], pending, "{said}");
        assert_eq!(answer["supported"], json!(!said.is_empty()), "{said}");
    }
    assert!(desk
        .commands()
        .iter()
        .all(|line| line == "session --reader kobo --status"));

    // A name that is not saved never reaches the command line.
    let reply = page.get("/api/reader/wifi?reader=attic");
    assert_eq!(reply.status, 404);
    assert_eq!(desk.commands().len(), 4);
}

#[cfg(unix)]
#[test]
fn turning_wifi_always_on_runs_the_session_command_and_answers_what_the_reader_now_says() {
    let (running, desk) = running("wifi-change");
    let page = running.open();
    let reply = page.post("/api/reader/wifi/set", &json!({ "on": true }).to_string());
    assert_eq!((reply.status, reply.kind().as_str()), (409, "refused"));

    save(&desk, "N365A1B2C3D4E", "kobo");
    save(&desk, "N365Z9Y8X7W6V", "study");
    for refused in [
        json!({ "on": true }),
        json!({ "on": "yes", "reader": "kobo" }),
        json!({ "reader": "kobo" }),
        json!({ "on": true, "reader": "kobo; sync" }),
    ] {
        let reply = page.post("/api/reader/wifi/set", &refused.to_string());
        assert_eq!(reply.status, 400, "{refused}");
    }
    assert!(desk.commands().is_empty());

    std::fs::write(
        desk.root.join("kobo.stdout"),
        wifi_status("true", "yes", "yes"),
    )
    .expect("said");
    let reply = page.post(
        "/api/reader/wifi/set",
        &json!({ "on": true, "reader": "study" }).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        reply.json(),
        json!({ "on": true, "supported": true, "pending_restart": true })
    );
    let reply = page.post(
        "/api/reader/wifi/set",
        &json!({ "on": false, "reader": "study" }).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    // The change is the command itself, which deletes the record an older
    // setup kept, and the answer is a fresh status. Nothing restarts.
    assert_eq!(
        desk.commands(),
        [
            "session --reader study --wifi-always-on on",
            "session --reader study --status",
            "session --reader study --wifi-always-on off",
            "session --reader study --status",
        ]
    );
}

#[cfg(unix)]
#[test]
fn a_reader_that_does_not_answer_is_refused_as_unreachable_for_wifi() {
    let (running, desk) = running("wifi-silent");
    let page = running.open();
    save(&desk, "N365A1B2C3D4E", "kobo");
    std::fs::write(desk.root.join("kobo.status"), "3").expect("status");
    let reply = page.get("/api/reader/wifi");
    assert_eq!((reply.status, reply.kind().as_str()), (502, "unreachable"));
    assert!(reply.error().starts_with("Couldn’t reach your Kobo."));
    let reply = page.post("/api/reader/wifi/set", &json!({ "on": true }).to_string());
    assert_eq!((reply.status, reply.kind().as_str()), (502, "unreachable"));
    // A change that failed is not followed by a status that would look like
    // an answer.
    assert_eq!(desk.commands().len(), 2);

    std::fs::write(desk.root.join("kobo.status"), "1").expect("status");
    let reply = page.post("/api/reader/wifi/set", &json!({ "on": true }).to_string());
    assert_eq!((reply.status, reply.kind().as_str()), (500, "failed"));
    assert!(
        reply.error().contains("said on the error stream"),
        "{}",
        reply.error()
    );
}

#[test]
fn the_report_is_the_one_the_command_writes_and_asking_for_it_starts_nothing() {
    let (running, desk) = running("report");
    let page = running.open();
    let reply = page.get("/api/report");
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["text"], "a report with no paths in it\n");
    assert!(desk.commands().is_empty());
    assert!(page.get("/api/state").json()["jobs"]
        .as_array()
        .expect("jobs")
        .is_empty());
}

#[cfg(unix)]
#[test]
fn an_account_is_connected_with_its_token_on_standard_input_and_never_on_the_command_line() {
    let (running, desk) = running("connect");
    let page = running.open();
    let connect = |body: serde_json::Value| page.post("/api/apps/connect", &body.to_string());
    let token = "eyJ0eXAiOiJKV1QifQ.long-lived";
    for refused in [
        json!({ "app": "almanac", "server": "https://ha.example", "token": token }),
        json!({ "app": "Home Panel", "server": "https://ha.example", "token": token }),
        json!({ "app": "homepanel", "server": "ha.example?x=1", "token": token }),
        json!({ "app": "homepanel", "server": "https://ha.example", "token": "" }),
        json!({ "app": "homepanel", "server": "https://ha.example", "token": "a\nb" }),
        json!({ "app": "homepanel", "server": "https://ha.example", "token": "x".repeat(kobo_protocol::MAX_APP_SECRET_BYTES + 1) }),
        json!({ "app": "homepanel", "server": "https://ha.example", "token": token, "reader": "attic" }),
        json!({ "app": "calibre-web", "server": "https://books.example", "token": "secret" }),
        json!({ "app": "calibre-web", "server": "https://books.example", "username": "a:b", "token": "secret" }),
    ] {
        let reply = connect(refused.clone());
        assert_eq!(reply.status, 400, "{refused}");
    }
    assert!(desk.commands().is_empty());

    let reply =
        connect(json!({ "app": "homepanel", "server": " ha.example:8123/ ", "token": token }));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Connecting Home Panel");
    assert_eq!(report["kind"], "send");
    assert_eq!(
        desk.commands(),
        ["connect homepanel --server https://ha.example:8123 --stdin"]
    );
    let handed = fs::read_to_string(desk.root.join("kobo.input")).expect("the token arrived");
    assert_eq!(handed, token);
    assert!(!report["text"].as_str().expect("text").contains(token));

    // A service with one address is not asked for it, and one that signs in
    // with a name and a password is given the name as its own word.
    save(&desk, "N365A1B2C3D4E", "kobo");
    let reply = connect(
        json!({ "app": "zotero-reader", "server": "https://elsewhere.example", "token": "key", "reader": "kobo" }),
    );
    page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(
        desk.commands().last().expect("a run"),
        "connect zotero-reader --stdin --reader kobo"
    );
    let reply = connect(
        json!({ "app": "calibre-web", "server": "https://books.example", "username": "ada", "token": "secret" }),
    );
    page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(
        desk.commands().last().expect("a run"),
        "connect calibre-web --server https://books.example/opds --username ada --stdin"
    );
}

/// Puts a Cobalt dictionary of one entry on a plugged-in reader's card.
#[cfg(unix)]
fn shelve(volume: &Path, file: &str) -> u64 {
    let folder = volume.join(".adds/cobalt/dictionaries");
    fs::create_dir_all(&folder).expect("dictionaries folder");
    let text = "apple\ta fruit that grows on a tree\n";
    fs::write(folder.join(file), text).expect("dictionary");
    text.len() as u64
}

#[cfg(unix)]
#[test]
fn a_readers_dictionaries_are_listed_from_its_card_and_removed_only_by_a_name_it_lists() {
    let (running, desk) = running("dictionaries");
    let page = running.open();
    let reader = desk.plug("reader", CLARA_BW, Some("0.3.37"));
    let listing = format!(
        "/api/dictionaries?volume={}",
        query_value(&reader.to_string_lossy())
    );
    let empty = page.get(&listing).json();
    assert_eq!(empty["dictionaries"], json!([]));
    assert_eq!(empty["most_files"], kobo_dict::MAX_DICTIONARIES);
    assert_eq!(empty["most_bytes"], kobo_dict::MAX_TOTAL_BYTES);

    let bytes = shelve(&reader, "webster.tsv");
    let answer = page.get(&listing).json();
    let listed = answer["dictionaries"].as_array().expect("dictionaries");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["files"], 1);
    assert_eq!(listed[0]["bytes"], bytes);
    assert_eq!(listed[0]["unloaded"], 0);
    assert_eq!(answer["files"], 1);
    assert_eq!(answer["bytes"], bytes);
    let name = listed[0]["name"].as_str().expect("a name").to_owned();
    // Nothing was run to find any of that out.
    assert!(desk.commands().is_empty());

    // A reader this server did not find for itself has no dictionaries to
    // list, wherever the page says it is.
    assert_eq!(page.get("/api/dictionaries?volume=%2Ftmp").status, 404);

    let remove = |name: &str| {
        page.post(
            "/api/dictionaries/remove",
            &json!({ "volume": reader.to_string_lossy(), "name": name }).to_string(),
        )
    };
    for unlisted in ["Oxford", "--volume", "../webster", ""] {
        assert_eq!(remove(unlisted).status, 404, "{unlisted:?}");
    }
    assert!(desk.commands().is_empty());
    let reply = remove(&name);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["removed"], name.as_str());
    assert_eq!(
        desk.commands(),
        [format!("dict remove {name} --volume {}", reader.display())]
    );
}

#[cfg(unix)]
#[test]
fn a_dictionary_is_received_whole_in_one_file_and_installed_from_a_folder_of_its_own() {
    let (running, desk) = running("dictionary-install");
    let page = running.open();
    let reader = desk.plug("reader", CLARA_BW, Some("0.3.37"));
    // A StarDict dictionary is three files, and one of them alone is told
    // what to do about it before a byte of it is kept.
    let alone = page.post_bytes(
        "/api/dictionaries/file?name=oxford.ifo",
        b"StarDict's dict ifo file",
    );
    assert_eq!(
        (alone.status, alone.kind().as_str()),
        (422, "unsupported_file")
    );
    assert!(alone.error().contains(".zip"), "{}", alone.error());
    let other = page.post_bytes("/api/dictionaries/file?name=notes.md", b"# notes");
    assert_eq!(
        (other.status, other.kind().as_str()),
        (422, "unsupported_file")
    );
    assert!(Desk::listing(&desk.root.join("scratch")).is_empty());

    let received = page
        .post_bytes(
            "/api/dictionaries/file?name=..%2F-Webster.TSV",
            b"apple\ta fruit\n",
        )
        .json();
    assert_eq!(received["name"], "Webster.TSV");
    assert_eq!(received["bytes"], 14);
    let install = |upload: &serde_json::Value| {
        page.post(
            "/api/dictionaries/install",
            &json!({ "volume": reader.to_string_lossy(), "upload": upload }).to_string(),
        )
    };
    let reply = install(&received["upload"]);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Installing a dictionary");
    assert_eq!(report["kind"], "reader");
    assert_eq!(report["volume"], reader.to_string_lossy().as_ref());
    assert_eq!(
        desk.commands(),
        [format!(
            "dict install Webster.TSV --volume {}",
            reader.display()
        )]
    );
    // The command ran beside the file and nothing else, and the file is
    // gone now that it has.
    assert!(report["text"]
        .as_str()
        .expect("text")
        .contains("beside: Webster.TSV \n"));
    assert!(Desk::listing(&desk.root.join("scratch")).is_empty());
    // A received file is installed once.
    assert_eq!(install(&received["upload"]).status, 404);

    // Nothing is received for a card that will not take it.
    desk.room.lock().expect("room").writable = Some(false);
    let again = page
        .post_bytes("/api/dictionaries/file?name=webster.zip", b"PK")
        .json();
    let refused = install(&again["upload"]);
    assert_eq!(
        (refused.status, refused.kind().as_str()),
        (409, "read_only")
    );
    assert_eq!(desk.commands().len(), 1);
}

#[test]
fn a_job_that_is_not_remembered_is_not_found() {
    let (running, _desk) = running("job-missing");
    let page = running.open();
    for query in ["", "?id=", "?id=abc", "?id=7", "?id=-1"] {
        assert_eq!(page.get(&format!("/api/job{query}")).status, 404, "{query}");
    }
}

#[test]
fn a_file_name_keeps_its_extension_and_loses_everything_that_could_do_harm() {
    assert_eq!(safe_name("Winter.cbz"), "Winter.cbz");
    assert_eq!(safe_name("/home/me/Winter.cbz"), "Winter.cbz");
    assert_eq!(safe_name("..\\..\\Winter.cbz"), "Winter.cbz");
    assert_eq!(safe_name("-rf"), "rf");
    assert_eq!(safe_name("--to=panels.cbz"), "to=panels.cbz");
    assert_eq!(safe_name("...cbz"), "cbz");
    assert_eq!(safe_name(""), "file");
    assert_eq!(safe_name(" . "), "file");
    assert_eq!(safe_name("a/"), "file");
    assert_eq!(safe_name("what?*<>.md"), "what____.md");
    let long = format!("{}.epub", "n".repeat(400));
    let kept = safe_name(&long);
    assert_eq!(kept.chars().count(), 96 + ".epub".len());
    assert_eq!(Path::new(&kept).extension(), Some("epub".as_ref()));
    assert_eq!(safe_name("caf\u{e9}.md"), "caf\u{e9}.md");
}

#[test]
fn only_a_web_address_passes_as_one() {
    assert_eq!(
        web_address(" https://example.org/a "),
        Some("https://example.org/a")
    );
    assert_eq!(
        web_address("HTTP://example.org"),
        Some("HTTP://example.org")
    );
    for other in [
        "https://",
        "http:/example.org",
        "//example.org",
        "-x",
        "https://a b",
        "https://a\tb",
        "mailto:a@example.org",
    ] {
        assert_eq!(web_address(other), None, "{other:?}");
    }
    assert_eq!(
        web_address(&format!("https://e.org/{}", "a".repeat(2048))),
        None
    );
}

#[test]
fn a_reader_stands_by_how_its_cobalt_compares_with_this_computers_release() {
    let release = "0.3.37".to_owned();
    let none = "no release".to_owned();
    assert_eq!(standing(None, Ok(&release)), "absent");
    assert_eq!(standing(None, Err(&none)), "absent");
    assert_eq!(standing(Some("0.3.37"), Ok(&release)), "current");
    assert_eq!(standing(Some("0.3.9"), Ok(&release)), "behind");
    assert_eq!(standing(Some("0.3.38"), Ok(&release)), "ahead");
    assert_eq!(standing(Some("0.10.0"), Ok(&release)), "ahead");
    assert_eq!(standing(Some("0.3.37"), Err(&none)), "unknown");
}

#[test]
fn a_plan_wrapped_for_a_terminal_is_one_entry_per_change_again() {
    assert_eq!(
        joined("would do one thing\n  and carry on\n   further\nwould do another\n"),
        [
            "would do one thing and carry on further",
            "would do another"
        ]
    );
    assert!(joined("").is_empty());
}

#[cfg(unix)]
#[test]
fn the_paperterm_panel_reads_the_stream_status_and_pairs_or_stops_with_the_stream_commands() {
    let (running, desk) = running("paperterm");
    let page = running.open();
    let status = json!({"command": "stream status", "data": {"paired": true, "reaches": false}});
    std::fs::write(desk.root.join("kobo.stdout"), format!("{status}\n")).expect("said");
    let reply = page.get("/api/reader/read?what=paperterm");
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json(), json!({"paired": true, "reaches": false}));
    assert_eq!(
        desk.commands().last().expect("a run"),
        "stream status --json"
    );

    // Pairing goes to a reader, so it names a saved one and nothing else.
    let pair = json!({"what": "paperterm", "action": "pair", "reader": "kobo"}).to_string();
    assert_eq!(page.post("/api/helper", &pair).status, 400);
    assert!(!desk
        .commands()
        .iter()
        .any(|line| line.starts_with("stream init")));
    save(&desk, "N365A1B2C3D4E", "kobo");
    let reply = page.post("/api/helper", &pair);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Pairing Paperterm");
    assert_eq!(
        desk.commands().last().expect("a run"),
        "stream init --reader kobo"
    );

    let stop = json!({"what": "paperterm", "action": "stop"}).to_string();
    let reply = page.post("/api/helper", &stop);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Stopping the stream");
    assert_eq!(desk.commands().last().expect("a run"), "stream stop");

    let open = json!({"what": "paperterm", "action": "terminal"}).to_string();
    assert_eq!(page.post("/api/helper", &open).status, 400);
}

/// What `kobo apps installed --json` prints for a reader on Wi-Fi whose
/// Cobalt can be asked, with one app on it. Only the test that runs the
/// kobo command through a shell reads it, so it is built where that test is.
#[cfg(unix)]
fn wifi_listing() -> String {
    let entry = json!({
        "id": "vault", "title": "Vault", "summary": "Keep notes.", "version": "1.2.0",
        "installed_version": "1.1.0", "update_available": true, "bytes": 700_000, "fits": true,
    });
    json!({
        "version": 1,
        "command": "apps installed",
        "data": {
            "cobalt_version": "0.3.69",
            "apps": ["vault"],
            "reader": { "device": "192.168.1.23", "cobalt_version": "0.3.69", "channel": "beta" },
            "entries": [entry],
        },
    })
    .to_string()
}

#[cfg(unix)]
#[test]
fn the_apps_on_a_saved_reader_are_read_over_wifi_with_the_kobo_command() {
    let (running, desk) = running("apps-wifi-installed");
    let page = running.open();
    // A name nothing is saved under never reaches a command line.
    let reply = page.get("/api/apps?reader=kobo");
    assert_eq!((reply.status, reply.kind().as_str()), (404, "not_found"));
    assert!(desk.commands().is_empty());

    save(&desk, "N365A1B2C3D4E", "kobo");
    std::fs::write(desk.root.join("kobo.stdout"), wifi_listing()).expect("said");
    let reply = page.get("/api/apps?reader=kobo");
    assert_eq!(reply.status, 200, "{}", reply.body);
    let answer = reply.json();
    assert_eq!(answer["apps"][0]["id"], "vault");
    assert_eq!(answer["apps"][0]["installed_version"], "1.1.0");
    assert_eq!(answer["reader"]["channel"], "beta");
    assert_eq!(desk.commands(), ["apps installed --json --reader kobo"]);

    // A reader whose Cobalt only names its apps cannot be offered updates
    // against, and says why.
    let older = json!({
        "version": 1, "command": "apps installed",
        "data": { "cobalt_version": "0.3.60", "apps": ["vault"] },
    });
    std::fs::write(desk.root.join("kobo.stdout"), older.to_string()).expect("said");
    let reply = page.get("/api/apps?reader=kobo");
    assert_eq!((reply.status, reply.kind().as_str()), (409, "too_old"));
    assert!(reply.error().contains("over Wi-Fi"), "{}", reply.error());
}

#[cfg(unix)]
#[test]
fn the_catalog_and_a_removal_over_wifi_are_the_kobo_commands_answers() {
    let (running, desk) = running("apps-wifi-change");
    let page = running.open();
    save(&desk, "N365A1B2C3D4E", "kobo");
    let catalog = json!({
        "version": 1, "command": "apps available",
        "data": { "reader": { "cobalt_version": "0.3.69" }, "apps": [{ "id": "atlas", "fits": false }] },
    });
    std::fs::write(desk.root.join("kobo.stdout"), catalog.to_string()).expect("said");
    let reply = page.post(
        "/api/apps/catalog",
        &json!({ "reader": "kobo" }).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["apps"][0]["fits"], json!(false));

    let removed = json!({
        "version": 1, "command": "apps remove",
        "data": { "reader": {}, "removed": { "id": "vault", "title": "Vault" }, "apps": [] },
    });
    std::fs::write(desk.root.join("kobo.stdout"), removed.to_string()).expect("said");
    let reply = page.post(
        "/api/apps/remove",
        &json!({ "reader": "kobo", "id": "vault" }).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["removed"]["title"], "Vault");
    assert_eq!(
        desk.commands(),
        [
            "apps available --json --reader kobo",
            "apps remove vault --json --reader kobo",
        ]
    );

    // What the command said went wrong is the reason the window shows, not
    // the command's name in front of it.
    std::fs::write(desk.root.join("kobo.status"), "1").expect("status");
    let reply = page.post(
        "/api/apps/remove",
        &json!({ "reader": "kobo", "id": "vault" }).to_string(),
    );
    assert_eq!((reply.status, reply.kind().as_str()), (500, "failed"));
    assert_eq!(reply.error(), "said on the error stream");
}

/// What `kobo dict list --json` prints for a reader with these dictionaries.
#[cfg(unix)]
fn dictionaries_said(names: &[&str]) -> String {
    json!({
        "dictionaries": names
            .iter()
            .map(|name| json!({ "name": name, "language": "en", "files": 1, "bytes": 4096, "unloaded": 0 }))
            .collect::<Vec<_>>(),
        "files": names.len(),
        "bytes": 4096 * names.len(),
        "most_files": 32,
        "most_bytes": 67_108_864,
    })
    .to_string()
}

#[cfg(unix)]
#[test]
fn the_dictionaries_of_a_saved_reader_are_asked_of_it_with_the_kobo_command() {
    let (running, desk) = running("dictionaries-wifi-list");
    let page = running.open();
    // A name nothing is saved under never reaches a command line.
    let reply = page.get("/api/dictionaries?reader=kobo");
    assert_eq!((reply.status, reply.kind().as_str()), (404, "not_found"));
    assert!(desk.commands().is_empty());

    save(&desk, "N365A1B2C3D4E", "kobo");
    std::fs::write(
        desk.root.join("kobo.stdout"),
        dictionaries_said(&["Webster"]),
    )
    .expect("said");
    let reply = page.get("/api/dictionaries?reader=kobo");
    assert_eq!(reply.status, 200, "{}", reply.body);
    let answer = reply.json();
    assert_eq!(answer["dictionaries"][0]["name"], "Webster");
    assert_eq!(answer["most_files"], 32);
    assert_eq!(desk.commands(), ["dict list --json --reader kobo"]);
}

#[cfg(unix)]
#[test]
fn a_dictionary_is_removed_from_a_saved_reader_only_by_a_name_the_reader_lists() {
    let (running, desk) = running("dictionaries-wifi-remove");
    let page = running.open();
    save(&desk, "N365A1B2C3D4E", "kobo");
    std::fs::write(
        desk.root.join("kobo.stdout"),
        dictionaries_said(&["Webster"]),
    )
    .expect("said");
    let remove = |name: &str| {
        page.post(
            "/api/dictionaries/remove",
            &json!({ "reader": "kobo", "name": name }).to_string(),
        )
    };
    for unlisted in ["Oxford", "--volume", ""] {
        let reply = remove(unlisted);
        assert_eq!(
            (reply.status, reply.kind().as_str()),
            (404, "not_found"),
            "{unlisted}"
        );
    }
    // Each of those asked the reader what it has and removed nothing.
    assert!(desk
        .commands()
        .iter()
        .all(|line| line == "dict list --json --reader kobo"));

    let reply = remove("Webster");
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["removed"], "Webster");
    let commands = desk.commands();
    assert_eq!(
        commands[commands.len() - 3..],
        [
            "dict list --json --reader kobo",
            "dict remove Webster --reader kobo",
            "dict list --json --reader kobo",
        ]
    );
    // A reader nothing is saved as is refused before anything runs.
    let reply = page.post(
        "/api/dictionaries/remove",
        &json!({ "reader": "attic", "name": "Webster" }).to_string(),
    );
    assert_eq!(reply.status, 400);
    assert_eq!(desk.commands().len(), commands.len());
}

#[cfg(unix)]
#[test]
fn installing_a_dictionary_on_a_saved_reader_is_a_job_that_names_the_reader_and_not_a_folder() {
    let (running, desk) = running("dictionaries-wifi-install");
    let page = running.open();
    save(&desk, "N365A1B2C3D4E", "kobo");
    let received = page
        .post_bytes(
            "/api/dictionaries/file?name=Webster.tsv",
            b"apple\ta fruit\n",
        )
        .json();
    // A reader nothing is saved as keeps the file for a second try.
    let reply = page.post(
        "/api/dictionaries/install",
        &json!({ "reader": "attic", "upload": received["upload"] }).to_string(),
    );
    assert_eq!(reply.status, 400);
    assert!(desk.commands().is_empty());

    let reply = page.post(
        "/api/dictionaries/install",
        &json!({ "reader": "kobo", "upload": received["upload"] }).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["title"], "Installing a dictionary");
    assert_eq!(report["ok"], json!(true), "{report}");
    assert_eq!(desk.commands(), ["dict install Webster.tsv --reader kobo"]);
}

#[cfg(unix)]
#[test]
fn installing_over_wifi_is_a_job_that_runs_the_install_command_for_the_saved_reader() {
    let (running, desk) = running("apps-wifi-install");
    let page = running.open();
    save(&desk, "N365A1B2C3D4E", "kobo");
    for refused in [
        json!({ "reader": "attic", "ids": ["vault"] }),
        json!({ "reader": "kobo", "ids": ["../vault"] }),
        json!({ "reader": "kobo" }),
    ] {
        let reply = page.post("/api/apps/install", &refused.to_string());
        assert_eq!(reply.status, 400, "{refused}");
    }
    assert!(desk.commands().is_empty());
    let reply = page.post(
        "/api/apps/install",
        &json!({ "reader": "kobo", "ids": ["vault", "musicstand"] }).to_string(),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().expect("a job"));
    assert_eq!(report["ok"], json!(true), "{report}");
    assert_eq!(
        desk.commands(),
        ["apps install vault musicstand --reader kobo"]
    );
}

#[cfg(unix)]
#[test]
fn browser_uploads_use_only_the_requested_saved_reader_and_a_private_drop() {
    let (running, desk) = running("browser-file");
    let page = running.open();
    save(&desk, "N365A1B2C3D4E", "kobo");
    for path in [
        "/api/app/file?app=frame&reader=attic&name=a.jpg",
        "/api/app/file?app=shell&reader=kobo&name=a.jpg",
        "/api/app/file?app=frame&reader=kobo&fit=other&name=a.jpg",
    ] {
        assert_eq!(page.post_bytes(path, b"photo").status, 400);
    }
    assert!(desk.commands().is_empty());
    let reply = page.post_bytes(
        "/api/app/file?app=wallpaper&reader=kobo&name=..%2F--picture.jpg",
        b"photo",
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let report = page.finished(reply.json()["job"].as_u64().unwrap());
    assert_eq!(report["ok"], true);
    let commands = desk.commands();
    assert_eq!(commands.len(), 1);
    assert!(commands[0].starts_with("wallpaper add "));
    assert!(commands[0].ends_with("/picture.jpg --reader kobo"));
}

#[test]
fn only_a_background_service_can_change_login_or_stop_from_the_page() {
    let (running, _desk) = running("service-control");
    let page = running.open();
    assert_eq!(page.get("/api/state").json()["daemon"], false);
    for action in ["status", "stop", "no-such-action"] {
        assert_eq!(
            page.post("/api/service", &json!({"action":action}).to_string())
                .status,
            400
        );
    }
}

#[cfg(unix)]
#[test]
fn the_sidekick_panel_uses_fixed_actions_and_pairs_only_a_saved_reader() {
    let (running, desk) = running("sidekick-web");
    let page = running.open();
    let ask = |action: &str| {
        page.post(
            "/api/helper",
            &json!({"what":"sidekick","action":action,"reader":"kobo"}).to_string(),
        )
    };
    assert_eq!(ask("pair").status, 400);
    assert_eq!(ask("run --foreground").status, 400);
    assert!(desk.commands().is_empty());
    save(&desk, "N365A1B2C3D4E", "kobo");
    for action in ["pair", "run", "test", "stop"] {
        let id = ask(action).json()["job"].as_u64().unwrap();
        assert_eq!(page.finished(id)["ok"], true);
    }
    assert_eq!(
        desk.commands(),
        [
            "sidekick init --reader kobo",
            "sidekick run",
            "sidekick test",
            "sidekick stop"
        ]
    );
}

#[cfg(unix)]
#[test]
fn wallabag_and_api_keys_keep_secrets_on_standard_input() {
    let (running, desk) = running("panel-sign-in");
    let page = running.open();
    let accounts = page.get("/api/accounts").json();
    assert_eq!(
        accounts["accounts"].as_array().unwrap().len(),
        crate::account::ACCOUNTS.len() + 1
    );
    let connect = |value: &Value| page.post("/api/apps/connect", &value.to_string());
    let mut data = json!({"app":"readlater","reader":"kobo","username":"ada","client":"abc",
        "server":"https://reader.example","secret":"client-secret","token":" password "});
    assert_eq!(connect(&data).status, 400);
    save(&desk, "N365A1B2C3D4E", "kobo");
    for key in ["server", "secret", "token", "username", "client"] {
        let mut missing = data.clone();
        missing[key] = json!("");
        assert_eq!(connect(&missing).status, 400);
    }
    data["server"] = json!("http://reader.example");
    assert_eq!(connect(&data).status, 400);
    assert!(desk.commands().is_empty());
    data["server"] = json!("https://reader.example/");
    let job = connect(&data).json()["job"].as_u64().unwrap();
    let done = page.finished(job);
    assert_eq!(done["ok"], true);
    let input = || fs::read_to_string(desk.root.join("kobo.input")).unwrap();
    assert_eq!(input(), r#"["client-secret"," password "]"#);
    assert_eq!(desk.commands(),["connect readlater --server https://reader.example --client-id abc --username ada --stdin --reader kobo"]);
    assert!(!done.to_string().contains("client-secret"));
    let body = json!({"action":"key-set","reader":"kobo","name":"openai","token":"fixture-key"});
    let job = page.post("/api/panels/run", &body.to_string()).json()["job"]
        .as_u64()
        .unwrap();
    assert_eq!(page.finished(job)["ok"], true);
    assert_eq!(
        desk.commands()[1],
        "secret set openai --stdin --reader kobo"
    );
    assert_eq!(input(), "fixture-key");
}

#[cfg(unix)]
#[test]
fn panel_actions_check_reader_file_type_and_single_use_before_starting() {
    let (running, desk) = running("panel-actions");
    let page = running.open();
    save(&desk, "N365A1B2C3D4E", "kobo");
    let run = |data: Value| page.post("/api/panels/run", &data.to_string());
    for data in [
        json!({"action":"shell"}),
        json!({"action":"key-remove","reader":"kobo","name":"--all"}),
        json!({"action":"key-list","reader":"attic"}),
        json!({"action":"feed-send","reader":"kobo"}),
        json!({"action":"pack-export","reader":"kobo","output":"../bad.csv"}),
        json!({"action":"pack-folder-send","reader":"kobo","folder":"../birds"}),
        json!({"action":"pack-folder-check","folder":"--sim"}),
        json!({"action":"wallpaper-agenda","reader":"kobo","folder":"/tmp/events.tsv"}),
    ] {
        assert!(matches!(run(data).status, 400 | 404));
    }
    let file = |name: &str| {
        page.post_bytes(&format!("/api/panels/file?name={name}"), b"test")
            .json()["upload"]
            .as_u64()
            .unwrap()
    };
    let package_id = file("Deck.apkg");
    assert_eq!(
        run(json!({"action":"cards-merge","files":[package_id,file("wrong.pdf")]})).status,
        400
    );
    assert_eq!(
        run(json!({"action":"cards-merge","files":[package_id,file("original.cobfc")]})).status,
        404
    );
    let args = |id| json!({"action":"feed-send","reader":"kobo","files":[id]});
    assert_eq!(run(args(file("foo.exe"))).status, 400);
    assert!(desk.commands().is_empty());
    let id = file("feed.opml");
    let response = run(args(id));
    assert_eq!(
        page.finished(response.json()["job"].as_u64().unwrap())["ok"],
        true
    );
    assert_eq!(run(args(id)).status, 404);
    let commands = desk.commands();
    assert_eq!(commands.len(), 1);
    assert!(commands[0].starts_with("feeds push "));
    assert!(commands[0].ends_with("/feed.opml --reader kobo"));
    let agenda = file("events.tsv");
    let args = json!({"action":"wallpaper-agenda","reader":"kobo","files":[agenda]});
    let response = run(args.clone());
    assert_eq!(
        page.finished(response.json()["job"].as_u64().unwrap())["ok"],
        true
    );
    assert_eq!(run(args).status, 404);
    let commands = desk.commands();
    assert!(commands[1].starts_with("wallpaper agenda "));
    assert!(commands[1].ends_with("/events.tsv --reader kobo"));
}

#[cfg(unix)]
#[test]
fn sync_status_retains_the_nested_folders_in_the_commands_pretty_json() {
    let (running, desk) = running("sync-pretty");
    let page = running.open();
    let status = json!({
        "format": "kobo-sync-status",
        "running": true,
        "folders": [{"id":"kobo-books","path":"/home/ada/Books","errors":0}],
    });
    std::fs::write(
        desk.root.join("kobo.stdout"),
        serde_json::to_string_pretty(&status).unwrap(),
    )
    .unwrap();
    let response = page.get("/api/reader/read?what=sync");
    assert_eq!(response.status, 200);
    assert_eq!(response.json(), status);
    assert_eq!(desk.commands(), ["sync status --json"]);
}

#[cfg(unix)]
#[test]
fn mirror_exclusions_take_one_app_name_and_ocr_and_login_use_fixed_commands() {
    let (running, desk) = running("panel-connections");
    let page = running.open();
    let post = |action: &str, application: &str| {
        page.post(
            "/api/panels/run",
            &json!({"action": action, "application": application}).to_string(),
        )
    };
    for invalid in [
        "",
        "  ",
        "--help",
        "Slack\nMail",
        "../Desktop/Mail",
        r"C:\Mail",
        &"x".repeat(257),
    ] {
        assert_eq!(post("mirror-never", invalid).status, 400);
        assert_eq!(post("mirror-allow", invalid).status, 400);
    }
    assert!(desk.commands().is_empty());
    let cases = [
        ("mirror-list", "mirror never"),
        ("mirror-never", "mirror never Text Editor"),
        ("mirror-allow", "mirror allow Text Editor"),
        ("mirror-ocr", "mirror ocr"),
        ("mirror-ocr-get", "mirror ocr get"),
        ("mirror-ocr-remove", "mirror ocr remove"),
        ("keeper-status", "sidekick background status"),
        ("keeper-on", "sidekick background on"),
        ("keeper-off", "sidekick background off"),
    ];
    for (action, expected) in cases {
        let response = post(action, " Text Editor ");
        let done = page.finished(response.json()["job"].as_u64().unwrap());
        assert_eq!(done["ok"], true);
        assert_eq!(desk.commands().last().unwrap(), expected);
    }
}

#[cfg(unix)]
#[test]
fn a_test_or_model_download_can_stop_with_its_child_but_other_work_cannot() {
    use std::time::{Duration, Instant};

    let (running, desk) = running("panel-stop");
    let page = running.open();
    let stop = |id| page.post("/api/job/stop", &json!({"id":id}).to_string());
    assert_eq!(page.post("/api/job/stop", "{}").status, 400);
    assert_eq!(stop(100_u64).status, 409);
    // The grandchild holds the output pipe open. Both processes must stop
    // for the relay threads to finish and the job to release its slot.
    crate::test_programs::write(
        &desk.root.join("kobo"),
        b"#!/bin/sh\nsleep 15 &\necho ready\nwait\n",
        0o755,
    )
    .unwrap();
    for (path, request, label) in [
        (
            "/api/helper",
            json!({"what":"sidekick","action":"test"}),
            "Stop waiting",
        ),
        (
            "/api/panels/run",
            json!({"action":"mirror-ocr-get"}),
            "Stop download",
        ),
    ] {
        let job = page.post(path, &request.to_string()).json()["job"]
            .as_u64()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let status = page.get(&format!("/api/job?id={job}")).json();
            if status["text"] == "ready\n" && status["cancel"] == label {
                break;
            }
            assert!(Instant::now() < deadline, "{status}");
            std::thread::sleep(Duration::from_millis(10));
        }
        let summaries = page.get("/api/state").json();
        assert_eq!(
            summaries["jobs"].as_array().unwrap().last().unwrap()["cancel"],
            label
        );
        assert_eq!(stop(job).status, 200);
        let result = page.finished(job);
        assert_eq!(result["ok"], false);
        assert_eq!(result["stopped"], true);
        assert!(result["cancel"].is_null());
        assert_eq!(stop(job).status, 409);
        assert!(Instant::now() < deadline);
    }
    let (release, held) = std::sync::mpsc::channel();
    let id = running
        .shared
        .jobs
        .start(
            Kind::Reader,
            "Installing Cobalt",
            None,
            move |_| {
                let _ = held.recv();
                Finish {
                    ok: true,
                    code: None,
                }
            },
            || {},
        )
        .unwrap();
    assert_eq!(stop(id).status, 409);
    release.send(()).unwrap();
    assert_eq!(page.finished(id)["ok"], true);
}

#[cfg(unix)]
#[test]
fn mirror_is_shown_web_addresses_and_never_a_path_typed_as_one() {
    let (running, desk) = running("panel-mirror");
    let page = running.open();
    let show = |address: &str| {
        page.post(
            "/api/panels/run",
            &json!({"action":"mirror-page","address":address}).to_string(),
        )
    };
    for refused in [
        "",
        "/etc/hosts",
        "--help",
        "file:///etc/hosts",
        "example.org",
    ] {
        assert_eq!(show(refused).status, 400, "{refused}");
    }
    assert!(desk.commands().is_empty());
    let response = show("https://example.org/a?b=c d");
    page.finished(response.json()["job"].as_u64().unwrap());
    assert_eq!(desk.commands(), ["mirror show https://example.org/a?b=c d"]);
}

#[cfg(unix)]
#[test]
fn mirror_is_turned_on_and_off_from_the_page_as_it_is_from_a_terminal() {
    let (running, desk) = running("panel-mirror-switch");
    let page = running.open();
    for word in ["on", "hold", "follow", "status", "off"] {
        let body = json!({"action": format!("mirror-{word}")}).to_string();
        let response = page.post("/api/panels/run", &body);
        page.finished(response.json()["job"].as_u64().unwrap());
    }
    assert_eq!(
        desk.commands(),
        [
            "mirror on",
            "mirror hold",
            "mirror follow",
            "mirror status",
            "mirror off"
        ]
    );
}

#[cfg(unix)]
#[test]
fn anki_downloads_are_opt_in_and_replacing_the_collection_requires_consent() {
    use std::fs;
    let (running, desk) = running("anki-web");
    let page = running.open();
    fs::write(
        desk.root.join("config/readers"),
        "reader = clara\nserial = N365410043013\naddress = 192.168.1.20\npaired = yes\n",
    )
    .unwrap();
    let folder = desk.root.join("home/Downloads");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("before.apkg"), b"old").unwrap();
    let request = |action: &str, name: &str| {
        page.post(
            "/api/anki/downloads",
            &json!({"action":action,"name":name}).to_string(),
        )
    };
    assert_eq!(
        request("list", "").json(),
        json!({"enabled":false,"files":[]})
    );
    assert_eq!(
        request("enable", "").json(),
        json!({"enabled":true,"files":[]})
    );
    for name in [
        "one.COLPKG",
        "collection.apkg",
        ".pending.apkg",
        "draft.apkg.part",
        "notes.txt",
    ] {
        fs::write(folder.join(name), b"test").unwrap();
    }
    std::os::unix::fs::symlink(folder.join("before.apkg"), folder.join("link.apkg")).unwrap();
    assert_eq!(
        request("list", "").json()["files"],
        json!(["collection.apkg", "one.COLPKG"])
    );
    for name in ["../one.COLPKG", "before.apkg", "link.apkg"] {
        assert_eq!(request("import", name).status, 400);
    }
    assert_eq!(
        request("ignore", "one.COLPKG").json()["files"],
        json!(["collection.apkg"])
    );
    assert_eq!(request("import", "one.COLPKG").status, 400);
    let offered = request("import", "collection.apkg").json();
    assert_eq!(offered["app"]["name"], "flashcards");
    assert_eq!(offered["app"]["replaces"], "collection of decks");
    let mut body = json!({"upload":offered["upload"],"to":"flashcards","reader":"clara"});
    assert_eq!(page.post("/api/send/start", &body.to_string()).status, 400);
    assert!(desk.commands().is_empty());
    body["replace"] = json!(true);
    let job = page.post("/api/send/start", &body.to_string()).json();
    let report = page.finished(job["job"].as_u64().unwrap());
    assert!(report["text"]
        .as_str()
        .unwrap()
        .contains("send collection.apkg --to flashcards --replace --reader clara"));
    assert_eq!(
        request("disable", "").json(),
        json!({"enabled":false,"files":[]})
    );
    assert!(!desk.root.join("config/offer-anki-downloads").exists());
}

#[cfg(unix)]
#[test]
fn web_send_queues_a_book_or_converted_pdf_for_the_chosen_reader() {
    let (running, desk) = running("send-book-options");
    let page = running.open();
    std::fs::write(
        desk.root.join("config/readers"),
        "reader = clara\nserial = N365410043013\naddress = 192.168.1.20\npaired = yes\n",
    )
    .expect("saved readers");
    std::fs::write(desk.root.join("cobalt-extract"), b"").expect("stand-in helper");
    for (name, convert, command) in [
        (
            "Dune.epub",
            false,
            "send Dune.epub --to books --reader clara --later",
        ),
        (
            "Proof.PDF",
            true,
            "send Proof.PDF --to books --reader clara --as-epub --later",
        ),
    ] {
        let offer = page
            .post_bytes(&format!("/api/send/file?name={name}"), b"document")
            .json();
        if convert {
            assert_eq!(offer["can_convert"], true);
        }
        let body = json!({"upload": offer["upload"], "reader": "clara", "to": "books", "later": true, "as_epub": convert});
        let reply = page.post("/api/send/start", &body.to_string());
        page.finished(reply.json()["job"].as_u64().expect("a job"));
        assert_eq!(desk.commands().last().expect("command"), command);
    }
}

#[test]
fn unsupported_send_options_refuse_before_consuming_the_upload() {
    let (running, desk) = running("send-options-refused");
    let page = running.open();
    let pdf = page
        .post_bytes("/api/send/file?name=Score.pdf", b"%PDF-1.4")
        .json();
    assert_eq!(pdf["can_convert"], false);
    let note = page
        .post_bytes("/api/send/file?name=Note.md", b"text")
        .json();
    for body in [
        json!({"upload":pdf["upload"], "to":"books", "as_epub":true}),
        json!({"upload":pdf["upload"], "to":"books", "later":"true"}),
        json!({"upload":pdf["upload"], "to":"musicstand", "later":true}),
        json!({"upload":pdf["upload"], "to":"musicstand", "resend":true}),
        json!({"upload":pdf["upload"], "to":"books", "resend":true,"later":true}),
        json!({"upload":pdf["upload"], "to":"books", "resend":"true"}),
        json!({"upload":pdf["upload"], "later":true}),
        json!({"upload":note["upload"], "to":"books", "as_epub":true}),
    ] {
        assert_eq!(
            page.post("/api/send/start", &body.to_string()).status,
            400,
            "{body}"
        );
    }
    assert!(desk.commands().is_empty());
    let body = json!({"upload":pdf["upload"], "to":"books", "resend":true});
    let reply = page.post("/api/send/start", &body.to_string());
    page.finished(reply.json()["job"].as_u64().expect("a job"));
    // The stand-in command is a shell script, which Windows cannot start.
    #[cfg(unix)]
    assert_eq!(desk.commands(), ["send Score.pdf --to books --resend"]);
}

#[cfg(unix)]
#[test]
fn web_send_validates_article_options_and_runs_clip() {
    let (running, desk) = running("send-article-options");
    let page = running.open();
    let address = "https://example.org/read";
    for options in [
        json!({"url":address,"pictures":"--out"}),
        json!({"url":address,"pictures":true}),
        json!({"url":address,"later":"yes"}),
    ] {
        assert_eq!(
            page.post("/api/send/address", &options.to_string()).status,
            400
        );
    }
    assert!(desk.commands().is_empty());
    for (pictures, flag) in [
        ("colour", " --colour"),
        ("none", " --no-pictures"),
        ("grey", ""),
    ] {
        let body = json!({"url":address,"pictures":pictures,"later":true});
        let reply = page.post("/api/send/address", &body.to_string());
        page.finished(reply.json()["job"].as_u64().expect("a job"));
        assert_eq!(
            desk.commands().last().expect("command"),
            &format!("clip {address}{flag} --later")
        );
    }
}

#[cfg(unix)]
#[test]
fn pairing_needs_an_explicit_local_address_name_and_confirmation() {
    let (running, desk) = running("web-pair-reader");
    let page = running.open();
    let pair = |name: &str, address: &str, confirmed: bool| {
        page.post(
            "/api/readers/pair",
            &json!({"name":name,"address":address,"confirmed":confirmed}).to_string(),
        )
    };
    for address in [
        "",
        "localhost",
        "8.8.8.8",
        "127.0.0.1",
        "100.128.0.1",
        "--help",
    ] {
        assert_eq!(pair("Clara", address, true).status, 400);
    }
    assert_eq!(pair("--help", "192.168.0.10", true).status, 400);
    assert_eq!(pair("Clara", "192.168.0.10", false).status, 400);
    assert!(desk.commands().is_empty());
    for address in ["192.168.0.10", "100.64.2.1"] {
        let job = pair("Clara", address, true).json()["job"].as_u64().unwrap();
        page.finished(job);
        let report = page.get(&format!("/api/job?id={job}")).json();
        assert_eq!(report["operation"], "pair");
    }
    assert_eq!(
        desk.commands(),
        [
            "pair Clara --device 192.168.0.10",
            "pair Clara --device 100.64.2.1"
        ]
    );
}

#[cfg(unix)]
#[test]
fn restore_can_be_previewed_on_usb_or_wifi_and_cannot_skip_the_backup() {
    let (running, desk) = running("web-restore");
    let page = running.open();
    let mount = desk.plug("restore-usb", CLARA_BW, Some("0.3.37"));
    save(&desk, "N365000000013", "Clara");
    let restore = |body: Value| page.post("/api/reader/restore", &body.to_string());
    for body in [
        json!({"reader":"Clara","action":"restore"}),
        json!({"reader":"Clara","action":"preview","volume":mount}),
        json!({"reader":"Clara","action":"preview","folder":"../other"}),
        json!({"reader":"Clara","action":"restore","confirmed":true,"folder":false}),
        json!({"reader":"Clara","action":"--no-backup"}),
        json!({"action":"preview"}),
    ] {
        assert_eq!(restore(body).status, 400);
    }
    assert!(desk.commands().is_empty());
    for body in [
        json!({"reader":"Clara","action":"preview"}),
        json!({"volume":mount,"action":"preview"}),
        json!({"volume":mount,"action":"restore","confirmed":true}),
    ] {
        let response = restore(body);
        assert_eq!(response.status, 200, "{}", response.body);
        page.finished(response.json()["job"].as_u64().unwrap());
    }
    let lines = desk.commands();
    assert_eq!(
        lines[0],
        "restore --non-interactive --dry-run --reader Clara"
    );
    assert_eq!(
        lines[1],
        format!(
            "restore --non-interactive --dry-run --volume {}",
            mount.display()
        )
    );
    assert_eq!(
        lines[2],
        format!(
            "restore --non-interactive --yes --volume {}",
            mount.display()
        )
    );
}
