//! Which background images a host must decode for a painted tree.

/// One background image the host should decode for a painted node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    /// Style node index, the key of `Source::node` and of the bitmap map.
    pub node: usize,
    /// The authored `url()` target: a `data:` URI, or whatever the page wrote.
    pub url: String,
    /// Painting area in CSS px.
    pub area: (u32, u32),
    pub spec: crate::bg_image::Spec,
}

impl Request {
    /// The size one tile paints at once the image's own size is known; a
    /// decoder that can render at a size (SVG) should be asked for exactly this.
    #[must_use]
    pub fn tile(&self, intrinsic: (u32, u32)) -> Option<(u32, u32)> {
        crate::bg_image::tile_size(self.spec.size, self.area, intrinsic)
    }
}

/// Every distinct background image URL the document's styles reference, in
/// first-use order: the inventory a host fetches (`data:` needs no fetch).
#[must_use]
pub fn sources(tree: &crate::style_tree::StyleTree) -> Vec<&str> {
    let mut seen = Vec::new();
    for node in &tree.nodes {
        let id = usize::from(node.style.decor.image);
        if id != 0 && !seen.contains(&id) {
            seen.push(id);
        }
    }
    seen.into_iter()
        .filter_map(|id| tree.bg_urls.get(id - 1).map(String::as_str))
        .collect()
}

/// The images to decode for what was actually painted, one per `BgImage`
/// command, so a host never decodes an image whose box did not paint.
#[must_use]
pub fn requests(
    tree: &crate::style_tree::StyleTree,
    commands: &[crate::display_list::Command],
) -> Vec<Request> {
    commands
        .iter()
        .filter_map(|command| {
            let crate::display_list::Command::BgImage { area, spec, source } = command else {
                return None;
            };
            let node = source.node?;
            let id = usize::from(tree.nodes.get(node)?.style.decor.image);
            Some(Request {
                node,
                url: tree.bg_urls.get(id.checked_sub(1)?)?.clone(),
                area: (area.width, area.height),
                spec: *spec,
            })
        })
        .collect()
}
