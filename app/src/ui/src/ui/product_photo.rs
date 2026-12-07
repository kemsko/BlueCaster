//! Product photos from manufacturer listings or an exact model match on Wikidata.

use std::future::Future;
use std::io::Cursor;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui_kit::{
    App, Asset, Div, FontWeight, Image, ImageFormat, IntoElement, ParentElement as _, Pixels, RenderOnce, Styled as _,
    Window, div, img, px,
};

use crate::theme::{self, ActivePalette as _};
use crate::ui::{IconName, icon};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Product {
    MotoBudsPlus,
    XiaomiSoundOutdoor,
}

impl Product {
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
        match name.replace(" +", "+").as_str() {
            "moto buds+" | "motorola moto buds+" | "xt2441-1" => Some(Self::MotoBudsPlus),
            "xiaomi sound outdoor" | "xiaomi sound outdoor speaker" | "mdz-38-db" => Some(Self::XiaomiSoundOutdoor),
            _ => None,
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::MotoBudsPlus => "Motorola · XT2441-1",
            Self::XiaomiSoundOutdoor => "Xiaomi · MDZ-38-DB",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::MotoBudsPlus => IconName::Headphones,
            Self::XiaomiSoundOutdoor => IconName::Speaker2,
        }
    }

    fn photo_url(self) -> &'static str {
        match self {
            Self::MotoBudsPlus => {
                "https://p2-ofp.static.pub/fes/cms/2025/01/26/v27dhrxzsl0gxnhgz68a5188sytiti587444.png"
            }
            Self::XiaomiSoundOutdoor => {
                "https://i05.appmifile.com/693_item_at/05/06/2025/c5d19505601338d319b5525ce59c3dae.png?thumb=1&w=256&q=85"
            }
        }
    }
}

struct ProductPhoto;

#[derive(Clone, Debug, Hash)]
enum PhotoKey {
    Known(Product),
    Model(String),
}

impl PhotoKey {
    fn from_name(name: &str) -> Option<Self> {
        if let Some(product) = Product::from_name(name) {
            return Some(Self::Known(product));
        }
        let name = normalize(name);
        // Treat only product-like names as search terms. Addresses, email
        // addresses and other arbitrary text have no use as model identifiers.
        let valid = name.len() <= 72
            && name.split_whitespace().count() >= 2
            && name.chars().any(char::is_alphabetic)
            && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '+' | '.'));
        valid.then_some(Self::Model(name))
    }
}

fn normalize(name: &str) -> String {
    name.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Asset for ProductPhoto {
    type Source = PhotoKey;
    type Output = Option<Arc<Image>>;

    fn load(key: PhotoKey, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            if cfg!(test) {
                return None;
            }
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(5)))
                .max_redirects(0)
                .user_agent("BlueCaster/3.0.6 (https://github.com/kemsko/BlueCaster)")
                .build()
                .into();
            let url = match key {
                PhotoKey::Known(product) => product.photo_url().to_owned(),
                PhotoKey::Model(name) => official_photo(&agent, &name).or_else(|| wikidata_photo(&agent, &name))?,
            };
            let bytes = agent.get(url).call().ok()?.body_mut().with_config().limit(1024 * 1024).read_to_vec().ok()?;
            let reader = image::ImageReader::new(Cursor::new(&bytes)).with_guessed_format().ok()?;
            let format = match reader.format()? {
                image::ImageFormat::Png => ImageFormat::Png,
                image::ImageFormat::Jpeg => ImageFormat::Jpeg,
                image::ImageFormat::WebP => ImageFormat::Webp,
                _ => return None,
            };
            let (w, h) = reader.into_dimensions().ok()?;
            (w > 0 && h > 0 && w <= 1600 && h <= 1600).then(|| Arc::new(Image::from_bytes(format, bytes)))
        }
    }
}

fn official_photo(agent: &ureq::Agent, name: &str) -> Option<String> {
    if !name.starts_with("realme ") {
        return None;
    }
    static STORE: OnceLock<Option<String>> = OnceLock::new();
    let listing = STORE.get_or_init(|| {
        agent
            .get("https://www.realme.com/in/store")
            .call()
            .ok()?
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_string()
            .ok()
    });
    store_photo(listing.as_deref()?, name)
}

fn store_photo(html: &str, model: &str) -> Option<String> {
    html.split("<a ").filter_map(|a| a.split_once("</a>").map(|(a, _)| a)).find_map(|a| {
        let (attrs, content) = a.split_once('>')?;
        let title = attrs.strip_prefix("title=\"").or_else(|| attrs.split_once(" title=\"").map(|(_, t)| t))?;
        let title = title.split_once('"')?.0;
        if normalize(title) != model {
            return None;
        }
        let url = content.split_once(" data-src=\"")?.1.split_once('"')?.0;
        url.starts_with("https://image01.realme.net/").then(|| url.replace("&amp;", "&"))
    })
}

fn wikidata_photo(agent: &ureq::Agent, model: &str) -> Option<String> {
    let mut search = agent
        .get("https://www.wikidata.org/w/api.php")
        .query("action", "wbsearchentities")
        .query("search", model)
        .query("language", "en")
        .query("format", "json")
        .query("limit", "8")
        .call()
        .ok()?;
    let result: serde_json::Value =
        serde_json::from_str(&search.body_mut().with_config().limit(128 * 1024).read_to_string().ok()?).ok()?;
    let mut matches = result["search"].as_array()?.iter().filter(|item| {
        let exact = [item["label"].as_str(), item["match"]["text"].as_str()]
            .into_iter()
            .flatten()
            .any(|s| normalize(s) == model);
        let description = normalize(item["description"].as_str().unwrap_or_default());
        exact
            && ["headphone", "earphone", "earbud", "headset", "speaker", "earbuds"]
                .iter()
                .any(|kind| description.contains(kind))
    });
    let id = matches.next()?["id"].as_str()?;
    if matches.next().is_some()
        || !id.strip_prefix('Q').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let mut claims = agent
        .get("https://www.wikidata.org/w/api.php")
        .query("action", "wbgetclaims")
        .query("entity", id)
        .query("property", "P18")
        .query("format", "json")
        .call()
        .ok()?;
    let result: serde_json::Value =
        serde_json::from_str(&claims.body_mut().with_config().limit(128 * 1024).read_to_string().ok()?).ok()?;
    let file = result["claims"]["P18"].as_array()?.first()?["mainsnak"]["datavalue"]["value"].as_str()?;
    let mut media = agent
        .get("https://commons.wikimedia.org/w/api.php")
        .query("action", "query")
        .query("titles", format!("File:{file}"))
        .query("prop", "imageinfo")
        .query("iiprop", "url")
        .query("iiurlwidth", "320")
        .query("format", "json")
        .query("formatversion", "2")
        .call()
        .ok()?;
    let result: serde_json::Value =
        serde_json::from_str(&media.body_mut().with_config().limit(128 * 1024).read_to_string().ok()?).ok()?;
    let url = result["query"]["pages"].as_array()?.first()?["imageinfo"].as_array()?.first()?["thumburl"].as_str()?;
    url.starts_with("https://upload.wikimedia.org/wikipedia/commons/").then(|| url.to_owned())
}

pub fn thumbnail(name: &str, fallback: IconName, size: f32) -> impl IntoElement + use<> {
    Thumbnail { photo_key: PhotoKey::from_name(name), fallback, size: px(size) }
}

#[derive(IntoElement)]
struct Thumbnail {
    photo_key: Option<PhotoKey>,
    fallback: IconName,
    size: Pixels,
}

impl RenderOnce for Thumbnail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = *cx.palette();
        let photo = self.photo_key.as_ref().and_then(|p| window.use_asset::<ProductPhoto>(p, cx).flatten());
        let background = if photo.is_some() { gpui_kit::rgb(0xe5edf5).into() } else { palette.surface_2 };
        let content = match photo {
            Some(photo) => img(photo).size_full().into_any_element(),
            None => icon(match self.photo_key {
                Some(PhotoKey::Known(p)) => p.icon(),
                _ => self.fallback,
            })
            .size(self.size * 0.4)
            .into_any_element(),
        };
        div()
            .size(self.size)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(palette.border)
            .bg(background)
            .text_color(palette.text_2)
            .child(content)
    }
}

pub fn identity(name: String, advertised_name: &str, address: String, fallback: IconName, size: f32, cx: &App) -> Div {
    let product = Product::from_name(advertised_name);
    let subtitle = product.map_or(address, |p| p.subtitle().into());
    div().flex().items_center().gap(theme::S3).min_w_0().child(thumbnail(advertised_name, fallback, size)).child(
        div()
            .flex()
            .flex_col()
            .gap_y(theme::S1)
            .min_w_0()
            .child(div().font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(name))
            .child(div().text_size(theme::FS_SMALL).text_color(cx.palette().text_2).truncate().child(subtitle)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_product_names_and_model_aliases_get_photos() {
        assert_eq!(Product::from_name("  MOTOROLA Moto   Buds + "), Some(Product::MotoBudsPlus));
        assert_eq!(Product::from_name("Xiaomi Sound Outdoor"), Some(Product::XiaomiSoundOutdoor));
        assert_eq!(Product::from_name("MDZ-38-DB"), Some(Product::XiaomiSoundOutdoor));
        for name in ["moto buds", "moto buds 2 plus", "Xiaomi Sound Outdoor Pro", "SmartTV 4K FFM"] {
            assert_eq!(Product::from_name(name), None, "{name}");
        }
    }

    #[test]
    fn realme_store_matches_exact_models_and_uses_the_product_cdn() {
        let store = r#"<a title="realme Buds Air6"><img data-src="https://image01.realme.net/air6.png"></a>
            <a title="realme Buds Air6 Pro"><div><img data-src="https://image01.realme.net/air6-pro.png?w=256&amp;h=256"></div></a>
            <a title="realme Buds Air7 Pro"><img data-src="https://example.invalid/air7-pro.png"></a>"#;
        assert_eq!(
            store_photo(store, "realme buds air6 pro").as_deref(),
            Some("https://image01.realme.net/air6-pro.png?w=256&h=256")
        );
        assert!(store_photo(store, "realme buds air7 pro").is_none());
        assert!(PhotoKey::from_name("00:11:22:33:44:55").is_none());
    }
}
