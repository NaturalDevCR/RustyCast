//! The look of the public page of a station.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::Store;
use crate::db::{Json, Result, StoreError, found};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageTheme {
    /// Like the device of the listener.
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PageBackground {
    /// Takes the colors of the current cover.
    #[default]
    Music,
    Color {
        color: String,
    },
    Gradient {
        from: String,
        to: String,
        /// In degrees, 180 goes from top to bottom.
        #[schema(minimum = 0, maximum = 360)]
        angle: u16,
    },
    /// The uploaded picture.
    Image {
        /// How much the picture fades into the background color, in percent.
        #[schema(minimum = 0, maximum = 100)]
        dim: u8,
        /// In pixels.
        #[schema(minimum = 0, maximum = 60)]
        blur: u8,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageLayout {
    /// Everything in one column.
    #[default]
    Column,
    /// On wide screens, the player on one side and the rest on the other.
    Split,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PagePosition {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CoverShape {
    Square,
    #[default]
    Rounded,
    Circle,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CoverSize {
    Small,
    Medium,
    #[default]
    Large,
}

/// A part of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageBlock {
    /// Logo, name, description and languages.
    Header,
    Cover,
    /// Title and artist.
    Track,
    Progress,
    /// Play button and volume.
    Player,
    /// Only appears if the station accepts requests.
    Requests,
    Recent,
    Text,
    Links,
    /// Link for other players.
    Apps,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct PageLink {
    pub label: String,
    /// `https:`, `http:`, `mailto:` or `tel:`.
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PageDesign {
    pub theme: PageTheme,
    /// `#rrggbb`, or empty for the one of RustyCast.
    pub accent: String,
    pub background: PageBackground,
    pub layout: PageLayout,
    pub position: PagePosition,
    /// Center the content vertically if there is room.
    pub middle: bool,
    /// Put the content on a translucent panel.
    pub card: bool,
    pub cover_shape: CoverShape,
    pub cover_size: CoverSize,
    pub show_name: bool,
    pub show_description: bool,
    pub show_languages: bool,
    pub show_volume: bool,
    /// What appears, in this order.
    pub blocks: Vec<PageBlock>,
    /// For the block `text`.
    pub text: String,
    pub links: Vec<PageLink>,
    /// Added after the styles of the page.
    pub css: String,
    /// Runs when the page is ready. Only administrators can change it, because it runs at the same
    /// address as the panel.
    pub js: String,
}

impl Default for PageDesign {
    fn default() -> Self {
        use PageBlock::*;
        Self {
            theme: PageTheme::default(),
            accent: String::new(),
            background: PageBackground::default(),
            layout: PageLayout::default(),
            position: PagePosition::default(),
            middle: false,
            card: false,
            cover_shape: CoverShape::default(),
            cover_size: CoverSize::default(),
            show_name: true,
            show_description: true,
            show_languages: true,
            show_volume: true,
            blocks: vec![Header, Cover, Track, Progress, Player, Requests, Recent, Apps],
            text: String::new(),
            links: Vec::new(),
            css: String::new(),
            js: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageImage {
    Background,
    Logo,
}

impl PageImage {
    pub fn name(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Logo => "logo",
        }
    }
}

impl Store {
    pub fn page(&self, station: i64) -> Result<PageDesign> {
        self.read(|c| {
            let page = c
                .prepare_cached("SELECT page FROM station WHERE id = ?1")?
                .query_row([station], |r| Ok(r.get::<_, Json<_>>(0)?.0))
                .optional()?;
            page.ok_or(StoreError::NotFound)
        })
    }

    pub fn set_page(&self, station: i64, page: &PageDesign) -> Result<()> {
        self.write(|t| {
            found(t.execute(
                "UPDATE station SET page = ?2 WHERE id = ?1",
                params![station, Json(page)],
            )?)
        })
    }

    /// Changes whenever another picture is stored.
    pub fn page_image_version(&self, station: i64, image: PageImage) -> Result<Option<i64>> {
        self.read(|c| {
            Ok(c.prepare_cached("SELECT version FROM page_image WHERE station = ?1 AND kind = ?2")?
                .query_row(params![station, image.name()], |r| r.get(0))
                .optional()?)
        })
    }

    /// Type and content.
    pub fn page_image(&self, station: i64, image: PageImage) -> Result<(String, Vec<u8>)> {
        self.read(|c| {
            let found = c
                .prepare_cached(
                    "SELECT mime, data FROM page_image WHERE station = ?1 AND kind = ?2",
                )?
                .query_row(params![station, image.name()], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            found.ok_or(StoreError::NotFound)
        })
    }

    pub fn set_page_image(
        &self,
        station: i64,
        image: PageImage,
        content: Option<(&str, &[u8])>,
    ) -> Result<()> {
        self.write(|t| {
            let key = params![station, image.name()];
            let Some((mime, data)) = content else {
                t.execute("DELETE FROM page_image WHERE station = ?1 AND kind = ?2", key)?;
                return Ok(());
            };
            t.execute(
                "INSERT INTO page_image (station, kind, mime, data, version)
                 VALUES (?1, ?2, ?3, ?4, unixepoch('subsec') * 1000)
                 ON CONFLICT DO UPDATE SET mime = excluded.mime, data = excluded.data,
                     version = max(excluded.version, version + 1)",
                params![station, image.name(), mime, data],
            )?;
            Ok(())
        })
    }
}
