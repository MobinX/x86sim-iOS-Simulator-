//! The icons (Lucide), as the SVG files GPUI asks for by path
use gpui_kit::{AssetSource, Result, SharedString, component::Icon};
use std::borrow::Cow;

#[path = "../../web/src/icons.rs"]
mod table;

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.trim_start_matches("icons/").trim_end_matches(".svg");
        let name = if name == "close" { "x" } else { name };
        Ok(table::ICONS.iter().find(|i| i.0 == name).map(|i| {
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#, i.1).into_bytes().into()
        }))
    }
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(vec![])
    }
}

pub fn icon(name: &str) -> Icon {
    Icon::empty().path(format!("icons/{name}.svg"))
}
