//! A position is supplied by the person reading this document. No network
//! lookup, device sensor, persistent grant or background polling is involved.
use crate::conv;
use crate::idl::{
    illegal_this, members, need, new_object, op, ro, this_single, Interface, INTERFACE,
};
use crate::page::{page, Part};
use crate::{task, LivePage};
use kobo_js::{Call, Marker, Obj, Res, Value, Vm};
use std::any::Any;
use std::time::SystemTime;

#[derive(Clone, Copy)]
struct Coordinates {
    latitude: f64,
    longitude: f64,
    accuracy: f64,
}
impl Coordinates {
    fn read(text: &str) -> Option<Self> {
        let mut fields = text.split(',').map(|s| s.trim().parse::<f64>().ok());
        let latitude = fields.next()??;
        let longitude = fields.next()??;
        let accuracy = fields.next().unwrap_or(Some(10_000.))?;
        (fields.next().is_none()
            && (-90.0..=90.0).contains(&latitude)
            && (-180.0..=180.0).contains(&longitude)
            && accuracy.is_finite()
            && accuracy > 0.)
            .then_some(Self {
                latitude,
                longitude,
                accuracy,
            })
    }
}
#[derive(Clone, Copy)]
struct Request {
    id: i32,
    success: Value,
    error: Value,
    watch: bool,
    queued: bool,
    timeout: bool,
}
#[derive(Default)]
struct Location {
    grant: Option<(String, Coordinates)>,
    next: i32,
    requests: Vec<Request>,
    /// Weak references to the permission objects returned to this window.
    statuses: Vec<Obj>,
}
impl Part for Location {
    fn per_window() -> bool {
        true
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        for r in &self.requests {
            m.value(r.success);
            m.value(r.error);
        }
    }
    fn swept(&mut self, m: &Marker) {
        self.statuses.retain(|&o| m.has_object(o));
    }
    fn weigh(&self) -> usize {
        self.requests.capacity() * std::mem::size_of::<Request>()
            + self.statuses.capacity() * std::mem::size_of::<Obj>()
    }
}

impl LivePage {
    /// Grant the current top-level HTTPS document a fixed latitude, longitude
    /// and optional radius in metres. Empty input revokes the grant. The UI
    /// must pass the origin displayed when the user opened the control.
    pub fn share_location(&mut self, origin: &str, text: &str) -> bool {
        let p = self.page();
        if p.realm != crate::windows::MAIN
            || !origin.starts_with("https://")
            || origin != p.origin.text()
            || p.document.is_none()
        {
            return false;
        }
        let grant = if text.trim().is_empty() {
            None
        } else {
            let Some(position) = Coordinates::read(text) else {
                return false;
            };
            if !allowed(&mut self.vm) {
                return false;
            }
            Some((origin.to_owned(), position))
        };
        let location = self.page().part::<Location>();
        let changed = if location.grant.is_some() != grant.is_some() {
            location.statuses.clone()
        } else {
            Vec::new()
        };
        location.grant = grant;
        // Recheck at delivery so that clearing a grant also covers pending fixes.
        let mut ids = Vec::new();
        for r in &mut location.requests {
            if r.watch && !r.queued {
                r.queued = true;
                ids.push(r.id);
            }
        }
        for o in changed {
            task::queue(&mut self.vm, notify, o.into());
        }
        for id in ids {
            task::queue(&mut self.vm, deliver, Value::num(id.into()));
        }
        true
    }
}

pub(crate) fn observe(vm: &mut Vm, object: Obj) {
    let p = page(vm);
    if p.realm == crate::windows::MAIN && p.document.is_some() {
        p.part::<Location>().statuses.push(object);
    }
}
fn notify(vm: &mut Vm, v: Value) -> Res<()> {
    if let Some(o) = v.as_object() {
        crate::event::fire(
            vm,
            crate::event::Target::Obj(o),
            "change",
            crate::event::QUIET,
        )?;
    }
    Ok(())
}
fn allowed(vm: &mut Vm) -> bool {
    if !crate::window::is_secure(vm) {
        return false;
    }
    let p = page(vm);
    p.realm == crate::windows::MAIN
        && p.document
            .is_some_and(|doc| crate::allow::has(p, doc, "geolocation"))
}
fn granted(vm: &mut Vm) -> Option<Coordinates> {
    let p = page(vm);
    let (origin, coords) = p.part_ref::<Location>()?.grant.as_ref()?;
    let coords = *coords;
    if origin != p.origin.text() {
        return None;
    }
    allowed(vm).then_some(coords)
}
pub(crate) fn permission(vm: &mut Vm) -> &'static str {
    if granted(vm).is_some() {
        "granted"
    } else {
        "denied"
    }
}
static GEO: Interface = Interface {
    name: "Geolocation",
    methods: &[
        op("getCurrentPosition", 1, request),
        op("watchPosition", 1, request).with(1),
        op("clearWatch", 1, clear),
    ],
    ..INTERFACE
};
fn request(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &GEO)?;
    need(vm, c, 1)?;
    let success = conv::callback(vm, c.arg(vm, 0))?;
    let error = c.arg(vm, 1);
    if !error.is_nullish() {
        conv::callback(vm, error)?;
    }
    let options = c.arg(vm, 2);
    let mut timeout = false;
    if !options.is_nullish() {
        if !options.is_object() {
            return Err(vm.type_error("Expected position options."));
        }
        let _ = conv::member(vm, options, "enableHighAccuracy")?;
        if let Some(age) = conv::member(vm, options, "maximumAge")? {
            vm.to_number(age)?;
        }
        if let Some(wait) = conv::member(vm, options, "timeout")? {
            timeout = vm.to_number(wait)?.max(0.0) < 1.0;
        }
    }
    let watch = c.data != 0;
    let location = page(vm).part::<Location>();
    location.next = location.next.checked_add(1).unwrap_or(1);
    let id = location.next;
    location.requests.push(Request {
        id,
        success,
        error,
        watch,
        queued: true,
        timeout,
    });
    let v = Value::num(id.into());
    task::queue(vm, deliver, v);
    Ok(if watch { v } else { Value::UNDEFINED })
}
fn clear(vm: &mut Vm, c: &Call) -> Res<Value> {
    this_single(vm, c, &GEO)?;
    need(vm, c, 1)?;
    let id = conv::long(vm, c.arg(vm, 0))?;
    page(vm)
        .part::<Location>()
        .requests
        .retain(|r| !r.watch || r.id != id);
    Ok(Value::UNDEFINED)
}

struct Failure(u32);
crate::idl::plain_data!(Failure, Coordinates);
static ERROR: Interface = Interface {
    name: "GeolocationPositionError",
    consts: &[
        ("PERMISSION_DENIED", 1),
        ("POSITION_UNAVAILABLE", 2),
        ("TIMEOUT", 3),
    ],
    attrs: &[ro("code", failure), ro("message", failure).with(1)],
    ..INTERFACE
};
fn failure(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(&Failure(code)) = vm.host_data::<Failure>(c.this) else {
        return illegal_this(vm);
    };
    Ok(if c.data == 0 {
        Value::num(code.into())
    } else {
        vm.new_str(if code == 1 {
            "Location sharing is off."
        } else {
            "Position request timed out."
        })
    })
}
static COORDS: Interface = Interface {
    name: "GeolocationCoordinates",
    attrs: &[
        ro("latitude", coord),
        ro("longitude", coord).with(1),
        ro("accuracy", coord).with(2),
        ro("altitude", coord).with(3),
        ro("altitudeAccuracy", coord).with(3),
        ro("heading", coord).with(3),
        ro("speed", coord).with(3),
    ],
    methods: &[op("toJSON", 0, coord).with(4)],
    ..INTERFACE
};
fn coord(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(&v) = vm.host_data::<Coordinates>(c.this) else {
        return illegal_this(vm);
    };
    Ok(match c.data {
        0 => Value::num(v.latitude),
        1 => Value::num(v.longitude),
        2 => Value::num(v.accuracy),
        3 => Value::NULL,
        _ => conv::dict(
            vm,
            &[
                ("latitude", Value::num(v.latitude)),
                ("longitude", Value::num(v.longitude)),
                ("accuracy", Value::num(v.accuracy)),
                ("altitude", Value::NULL),
                ("altitudeAccuracy", Value::NULL),
                ("heading", Value::NULL),
                ("speed", Value::NULL),
            ],
        )
        .into(),
    })
}
struct Position(Value, f64);
impl kobo_js::data::HostData for Position {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn trace(&self, m: &mut Marker) {
        m.value(self.0);
    }
}
static POSITION: Interface = Interface {
    name: "GeolocationPosition",
    attrs: &[ro("coords", position), ro("timestamp", position).with(1)],
    methods: &[op("toJSON", 0, position).with(2)],
    ..INTERFACE
};
fn position(vm: &mut Vm, c: &Call) -> Res<Value> {
    let Some(&Position(coords, stamp)) = vm.host_data::<Position>(c.this) else {
        return illegal_this(vm);
    };
    Ok(match c.data {
        0 => coords,
        1 => Value::num(stamp),
        _ => conv::dict(vm, &[("coords", coords), ("timestamp", Value::num(stamp))]).into(),
    })
}

fn deliver(vm: &mut Vm, id: Value) -> Res<()> {
    let id = id.as_num().unwrap_or_default() as i32;
    let fix = granted(vm);
    let requests = &mut page(vm).part::<Location>().requests;
    let Some(index) = requests.iter().position(|r| r.id == id) else {
        return Ok(());
    };
    let r = requests[index];
    if !r.watch || fix.is_none() || r.timeout {
        requests.swap_remove(index);
    } else {
        requests[index].queued = false;
    }
    if let Some(coords) = fix.filter(|_| !r.timeout) {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as f64;
        let object = new_object(vm, &COORDS, coords);
        let pos = new_object(vm, &POSITION, Position(object.into(), now));
        vm.call(r.success, Value::UNDEFINED, &[pos.into()])?;
    } else if !r.error.is_nullish() {
        let failure = new_object(vm, &ERROR, Failure(if fix.is_some() { 3 } else { 1 }));
        vm.call(r.error, Value::UNDEFINED, &[failure.into()])?;
    }
    Ok(())
}
pub fn install(vm: &mut Vm) {
    for i in [&GEO, &POSITION, &COORDS, &ERROR] {
        crate::idl::install(vm, i);
    }
    let nav = crate::idl::install(vm, &crate::location::NAVIGATOR);
    members(
        vm,
        nav,
        &[ro("geolocation", |vm, c| {
            crate::location::this_navigator(vm, c)?;
            Ok(crate::kept::the_one(vm, &GEO).into())
        })],
        &[],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{net::Offline, Options};
    use std::time::Duration;
    const SITE: &str = "https://news.example:8443";
    fn open(origin: &str, policy: &str) -> LivePage {
        let mut options = Options::default();
        if !policy.is_empty() {
            options
                .headers
                .push(("Permissions-Policy".into(), policy.into()));
        }
        let mut live = LivePage::new(&format!("{origin}/page"), options, Box::new(Offline::new()));
        live.read("<!doctype html><p>test");
        live.end();
        live.run(Duration::from_millis(100));
        live
    }
    fn said(live: &mut LivePage) -> String {
        live.run(Duration::from_millis(100));
        live.eval("log.join(' ')").unwrap()
    }
    #[test]
    fn geolocation_is_opt_in_for_one_secure_document() {
        let mut p = open(SITE, "");
        for invalid in [
            "NaN,2", "-90,181", "90,-181", "-91,12", "0,0,inf", "1,2,0", "1,2,-4", "1,2,3,4",
        ] {
            assert!(!p.share_location(SITE, invalid));
        }
        assert!(!p.share_location("https://news.example", "5,6"));
        assert!(!p.share_location("https://other.example", "5,6"));
        p.eval("var log=[], g=navigator.geolocation, ok=p=>log.push(p.coords.latitude), no=e=>log.push(e.code);g.getCurrentPosition(ok,no);log.push('sync')").unwrap();
        assert_eq!(said(&mut p), "sync 1");
        assert!(p.share_location(SITE, "-33.2, 151.1, 5000"));
        p.eval("var statusHere; navigator.permissions.query({name:'geolocation'}).then(s=>{statusHere=s;log.push(s.state)});g.getCurrentPosition(p=>{let c=p.coords;log.push(c===p.coords,c.latitude,c.longitude,c.accuracy,c.speed===null,c.altitude===null,p.timestamp>0,JSON.parse(JSON.stringify(p)).coords.longitude)},no)").unwrap();
        assert_eq!(
            said(&mut p),
            "sync 1 granted true -33.2 151.1 5000 true true true 151.1"
        );
        p.eval(
            "log=[];g.clearWatch(g.watchPosition(ok,no));g.getCurrentPosition(ok,no,{timeout:0})",
        )
        .unwrap();
        assert_eq!(said(&mut p), "3");
        p.eval(
            "log=[];statusHere.onchange=()=>log.push(statusHere.state);g.getCurrentPosition(ok,no)",
        )
        .unwrap();
        assert!(p.share_location(SITE, ""));
        assert_eq!(said(&mut p), "1 denied");
        assert_eq!(p.eval("statusHere.state").unwrap(), "denied");
        assert!(p.eval("g.getCurrentPosition(1)").is_err());
        assert!(p.share_location(SITE, "0,0"));
        let mut next = open(SITE, "");
        next.eval("var log=[];navigator.geolocation.getCurrentPosition(p=>log.push('yes'),e=>log.push(e.code))").unwrap();
        assert_eq!(said(&mut next), "1");
    }
    #[test]
    fn geolocation_watch_follows_changes_and_stops_at_revocation() {
        let mut p = open(SITE, "");
        assert!(p.share_location(SITE, "4,5"));
        p.eval("var log=[], g=navigator.geolocation;var id=g.watchPosition(p=>log.push(p.coords.latitude,p.coords.accuracy),e=>log.push(e.code));").unwrap();
        assert_eq!(said(&mut p), "4 10000");
        assert!(p.share_location(SITE, "5,6,400"));
        assert_eq!(said(&mut p), "4 10000 5 400");
        assert!(p.share_location(SITE, ""));
        assert_eq!(said(&mut p), "4 10000 5 400 1");
        assert!(p.share_location(SITE, "1,1"));
        assert_eq!(said(&mut p), "4 10000 5 400 1");
    }
    #[test]
    fn geolocation_stays_out_of_frames_even_when_the_policy_allows_it() {
        let options = Options {
            frames: crate::live::Frames::All,
            ..Options::default()
        };
        let body = "<script>var log=[];onmessage=e=>log.push(e.data)</script>
            <iframe src=/local></iframe><iframe allow=geolocation src=https://away.example/></iframe>";
        let inner = "<script>onmessage=()=>navigator.geolocation.getCurrentPosition(
            p=>parent.postMessage('shared','*'),e=>parent.postMessage(e.code,'*'))</script>";
        let (mut p, _) = crate::frame_tests::shown_with(options, body, inner);
        assert!(p.share_location("https://example.com", "10,20"));
        p.eval("frames[0].postMessage('get','*');frames[1].postMessage('get','*')")
            .unwrap();
        assert_eq!(said(&mut p), "1 1");
    }
    #[test]
    fn geolocation_respects_the_header_and_transport() {
        let mut denied = open(SITE, "geolocation=()");
        assert!(!denied.share_location(SITE, "10,15"));
        let mut plain = open("http://news.example", "");
        assert!(!plain.share_location("http://news.example", "10,15"));
        assert_eq!(
            plain.eval("typeof navigator.geolocation").unwrap(),
            "undefined"
        );
    }
}
