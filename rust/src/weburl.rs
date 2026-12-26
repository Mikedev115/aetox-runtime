//! `URL`, by the parser of Servo: the rules are the WHATWG's and long, and an
//! address that this runtime reads in another way than the server it goes to is a
//! hole (`/\evil.example` is another host). The class around it is in
//! `js/prelude.js`; here an address is its href.

use crate::host::js_str;
use url::{quirks, Url};

/// Every part of the address, each after a zero.
fn parts(u: &Url) -> String {
    [
        quirks::href(u), quirks::protocol(u), quirks::username(u), quirks::password(u), quirks::host(u), quirks::hostname(u),
        quirks::port(u), quirks::pathname(u), quirks::search(u), quirks::hash(u), &quirks::origin(u),
    ]
    .join("\0")
}

fn answer(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue<v8::Value>, s: &str) {
    if let Some(v) = v8::String::new(scope, s) {
        rv.set(v.into());
    }
}

/// `urlParse(address, base?)`: its parts, or undefined when it is none.
pub fn cb_url_parse(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let input = js_str(scope, a.get(0));
    let base = if a.get(1).is_undefined() {
        None
    } else {
        match Url::parse(&js_str(scope, a.get(1))) {
            Ok(b) => Some(b),
            Err(_) => return,
        }
    };
    if let Ok(u) = Url::options().base_url(base.as_ref()).parse(&input) {
        answer(scope, &mut rv, &parts(&u));
    }
}

/// `urlSet(href, part, value)`: the parts after it. A value that cannot be leaves
/// the address as it was.
pub fn cb_url_set(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let Ok(mut u) = Url::parse(&js_str(scope, a.get(0))) else { return };
    let v = js_str(scope, a.get(2));
    match js_str(scope, a.get(1)).as_str() {
        "protocol" => drop(quirks::set_protocol(&mut u, &v)),
        "username" => drop(quirks::set_username(&mut u, &v)),
        "password" => drop(quirks::set_password(&mut u, &v)),
        "host" => drop(quirks::set_host(&mut u, &v)),
        "hostname" => drop(quirks::set_hostname(&mut u, &v)),
        "port" => drop(quirks::set_port(&mut u, &v)),
        "pathname" => quirks::set_pathname(&mut u, &v),
        "search" => quirks::set_search(&mut u, &v),
        "hash" => quirks::set_hash(&mut u, &v),
        _ => {}
    }
    answer(scope, &mut rv, &parts(&u));
}

/// `urlDomain(name, toUnicode)`.
pub fn cb_url_domain(scope: &mut v8::PinScope, a: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue<v8::Value>) {
    let s = js_str(scope, a.get(0));
    let out = if a.get(1).boolean_value(scope) { quirks::domain_to_unicode(&s) } else { quirks::domain_to_ascii(&s) };
    answer(scope, &mut rv, &out);
}
