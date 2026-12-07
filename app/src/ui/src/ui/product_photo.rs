//! Product photos from a small, exact-name catalog. The HTTP request only
//! uses a manufacturer's fixed URL, with no device name or address in it.

use std::future::Future;
use std::sync::Arc;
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

impl Asset for ProductPhoto {
    type Source = Product;
    type Output = Option<Arc<Image>>;

    fn load(product: Product, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            if cfg!(test) {
                return None;
            }
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(5)))
                .max_redirects(0)
                .build()
                .into();
            let bytes = agent
                .get(product.photo_url())
                .call()
                .ok()?
                .body_mut()
                .with_config()
                .limit(1024 * 1024)
                .read_to_vec()
                .ok()?;
            bounded_png(&bytes).then(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
        }
    }
}

fn bounded_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && bytes.get(16..24).is_some_and(|size| {
            size.chunks_exact(4).all(|n| (1..=1600).contains(&u32::from_be_bytes([n[0], n[1], n[2], n[3]])))
        })
}

pub fn thumbnail(name: &str, fallback: IconName, size: f32) -> impl IntoElement + use<> {
    Thumbnail { product: Product::from_name(name), fallback, size: px(size) }
}

#[derive(IntoElement)]
struct Thumbnail {
    product: Option<Product>,
    fallback: IconName,
    size: Pixels,
}

impl RenderOnce for Thumbnail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = *cx.palette();
        let photo = self.product.and_then(|p| window.use_asset::<ProductPhoto>(&p, cx).flatten());
        let background = if photo.is_some() { gpui_kit::rgb(0xe5edf5).into() } else { palette.surface_2 };
        let content = match photo {
            Some(photo) => img(photo).size_full().into_any_element(),
            None => icon(self.product.map_or(self.fallback, Product::icon)).size(self.size * 0.4).into_any_element(),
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
    div().flex().items_center().gap(theme::S3).min_w_0().child(Thumbnail { product, fallback, size: px(size) }).child(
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
}
