//! What closed `details` and `hidden=until-found` keep out of sight comes out
//! when the reader is taken there, by a link into the page for example.

use crate::event::{fire, Target, BUBBLES};
use crate::page::{page, Page};
use kobo_dom::{local_name, NodeId};
use kobo_js::{Res, Vm};

fn is_until_found(p: &Page, n: NodeId) -> bool {
    let hidden = p.dom.attr(n, &local_name!("hidden"));
    hidden.is_some_and(|v| v.to_str().eq_ignore_ascii_case("until-found"))
}

/// Opens everything around `n` that keeps it out of sight.
pub fn reveal(vm: &mut Vm, n: NodeId) -> Res<()> {
    // Gathered first, as what scripts do on the way changes nothing about it.
    let p = page(vm);
    let mut closed = Vec::new();
    let mut at = Some(n);
    while let Some(n) = at {
        if is_until_found(p, n) {
            closed.push((n, false));
        }
        at = crate::focus::flat_parent(p, n);
        let Some(d) = at else { break };
        if p.dom.is_html(d, &local_name!("details")) && !crate::focus::is_details_summary(p, n) {
            closed.push((d, true));
        }
    }
    for (n, is_details) in closed {
        if !page(vm).dom.node(n).connected {
            break;
        }
        if is_details {
            let open = local_name!("open");
            if !page(vm).dom.has_attr(n, &open) {
                page(vm).dom.set_attr(n, open, "".into());
                crate::changes::settle(vm)?;
            }
            continue;
        }
        fire(vm, Target::Node(n), "beforematch", BUBBLES)?;
        crate::script::checkpoint(vm)?;
        let p = page(vm);
        if !p.dom.node(n).connected {
            break;
        }
        if is_until_found(p, n) {
            p.dom.remove_attr(n, &local_name!("hidden"));
            crate::changes::settle(vm)?;
        }
    }
    Ok(())
}
