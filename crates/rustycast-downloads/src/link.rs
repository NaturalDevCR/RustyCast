//! What somebody types: an address of a known site, one of another site, or words to look for.
//!
//! Addresses of known sites are never passed on as they come. Only what identifies the song or the
//! list is taken from them, and a new address is made from it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

use serde::{Deserialize, Serialize};
use ureq::http::Uri;
use utoipa::ToSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = DownloadSource)]
pub enum Source {
    Youtube,
    Soundcloud,
    /// Only tells which songs there are. They come from YouTube.
    Spotify,
    /// Like Spotify.
    Deezer,
    /// Any other site that yt-dlp knows.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Track,
    Album,
    Playlist,
}

impl Source {
    /// Whether it has names but no sound.
    pub fn is_catalogue(self) -> bool {
        matches!(self, Self::Spotify | Self::Deezer)
    }
}

/// Something on a known site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub source: Source,
    pub kind: Kind,
    /// Only made of characters that are safe in an address.
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Link(Link),
    /// Leads to a link of a known site. See [`follow`].
    Short(String),
    /// An address of another site.
    Site(String),
    Search(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("type a link or something to look for")]
    Empty,
    #[error("this address cannot be used")]
    Invalid,
    #[error("only links to songs, albums and playlists can be used")]
    Unsupported,
    #[error("this short link leads nowhere")]
    Lost,
    #[error("this address belongs to a private network")]
    Private,
}

/// Longest text that is accepted.
const LONGEST: usize = 2000;
const LONGEST_SEARCH: usize = 200;
const REDIRECTS: usize = 3;

impl Link {
    fn new(source: Source, kind: Kind, id: impl Into<String>) -> Self {
        Self { source, kind, id: id.into() }
    }

    pub fn url(&self) -> String {
        let id = &self.id;
        match (self.source, self.kind) {
            (Source::Youtube, Kind::Track) => format!("https://www.youtube.com/watch?v={id}"),
            (Source::Youtube, _) if id.starts_with("MPREb_") => {
                format!("https://music.youtube.com/browse/{id}")
            }
            (Source::Youtube, _) => format!("https://www.youtube.com/playlist?list={id}"),
            (Source::Soundcloud, _) => format!("https://soundcloud.com/{id}"),
            (Source::Spotify, kind) => format!("https://open.spotify.com/{}/{id}", kind.path()),
            (Source::Deezer, kind) => format!("https://www.deezer.com/{}/{id}", kind.path()),
            (Source::Other, _) => id.clone(),
        }
    }
}

/// Letters, digits, `-` and `_`.
fn plain(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Whether a host is a domain or something below it.
fn within(host: &str, domain: &str) -> bool {
    host.strip_suffix(domain).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

const KNOWN: [&str; 7] = [
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "soundcloud.com",
    "spotify.com",
    "spotify.link",
    "deezer.com",
];

impl Kind {
    /// How Spotify and Deezer call it in their addresses.
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Playlist => "playlist",
        }
    }

    fn of_path(path: &str) -> Option<Self> {
        [Self::Track, Self::Album, Self::Playlist].into_iter().find(|kind| kind.path() == path)
    }
}

struct Address<'a> {
    host: String,
    parts: Vec<&'a str>,
    query: &'a str,
}

impl Address<'_> {
    /// The value of a parameter, if it is made of safe characters. Others mean nothing here.
    fn parameter(&self, name: &str) -> Option<&str> {
        let pairs = self.query.split('&').filter_map(|pair| pair.split_once('='));
        pairs.filter(|(n, _)| *n == name).map(|(_, value)| value).find(|v| plain(v))
    }
}

/// Finds out what a text means. Uses no network.
pub fn read(text: &str) -> Result<Target, LinkError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(LinkError::Empty);
    }
    if text.len() > LONGEST || text.chars().any(char::is_control) {
        return Err(LinkError::Invalid);
    }
    // What the program of Spotify copies.
    if let Some(uri) = text.strip_prefix("spotify:") {
        return match uri.split(':').collect::<Vec<_>>()[..] {
            [kind, id] | ["user", _, kind, id] => spotify(kind, id),
            _ => Err(LinkError::Unsupported),
        };
    }
    let one_word = !text.contains(char::is_whitespace);
    let lower = text.to_ascii_lowercase();
    let address = if lower.starts_with("https://") || lower.starts_with("http://") {
        text.to_owned()
    } else if one_word && lower.contains("://") {
        return Err(LinkError::Invalid);
    } else if one_word
        && lower.split_once('/').is_some_and(|(host, _)| KNOWN.iter().any(|d| within(host, d)))
    {
        format!("https://{text}")
    } else if text.chars().count() > LONGEST_SEARCH {
        return Err(LinkError::Invalid);
    } else {
        return Ok(Target::Search(text.to_owned()));
    };
    // Browsers show some characters that an address cannot hold.
    let address: String = address
        .bytes()
        .map(|b| if b.is_ascii() { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect();
    let uri: Uri = address.parse().map_err(|_| LinkError::Invalid)?;
    let authority = uri.authority().ok_or(LinkError::Invalid)?;
    // Names in an address are only used to deceive, or are a secret that should not be here.
    if authority.as_str().contains('@') {
        return Err(LinkError::Invalid);
    }
    let host = authority.host().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err(LinkError::Invalid);
    }
    let address = Address {
        parts: uri.path().split('/').filter(|p| !p.is_empty()).collect(),
        query: uri.query().unwrap_or_default(),
        host,
    };
    let known = |domain| within(&address.host, domain);
    if known("youtu.be") {
        let id = address.parts.first().copied().filter(|id| is_video(id));
        id.map(video).ok_or(LinkError::Unsupported)
    } else if known("youtube.com") || known("youtube-nocookie.com") {
        youtube(&address)
    } else if address.host == "on.soundcloud.com" {
        match address.parts[..] {
            [code] if plain(code) => Ok(Target::Short(format!("https://on.soundcloud.com/{code}"))),
            _ => Err(LinkError::Unsupported),
        }
    } else if known("soundcloud.com") {
        soundcloud(&address)
    } else if known("spotify.link") {
        match address.parts[..] {
            [code] if plain(code) => Ok(Target::Short(format!("https://spotify.link/{code}"))),
            _ => Err(LinkError::Unsupported),
        }
    } else if known("spotify.com") {
        match address.parts[..] {
            // A language or another view can come first.
            [.., kind, id] => spotify(kind, id),
            _ => Err(LinkError::Unsupported),
        }
    } else if address.host == "link.deezer.com" {
        match address.parts[..] {
            ["s", code] if plain(code) => {
                Ok(Target::Short(format!("https://link.deezer.com/s/{code}")))
            }
            _ => Err(LinkError::Unsupported),
        }
    } else if known("deezer.com") {
        match address.parts[..] {
            [kind, id] | [_, kind, id] => deezer(kind, id),
            _ => Err(LinkError::Unsupported),
        }
    } else {
        Ok(Target::Site(uri.to_string()))
    }
}

fn spotify(kind: &str, id: &str) -> Result<Target, LinkError> {
    let kind = Kind::of_path(kind).filter(|_| is_spotify(id)).ok_or(LinkError::Unsupported)?;
    Ok(Target::Link(Link::new(Source::Spotify, kind, id)))
}

pub(crate) fn is_spotify(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn deezer(kind: &str, id: &str) -> Result<Target, LinkError> {
    let number = (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
    let kind = Kind::of_path(kind).filter(|_| number).ok_or(LinkError::Unsupported)?;
    Ok(Target::Link(Link::new(Source::Deezer, kind, id)))
}

fn is_video(id: &str) -> bool {
    id.len() == 11 && plain(id)
}

fn video(id: &str) -> Target {
    Target::Link(Link::new(Source::Youtube, Kind::Track, id))
}

fn youtube(address: &Address) -> Result<Target, LinkError> {
    let list = |id: &str| {
        let album = id.starts_with("OLAK5uy_") || id.starts_with("MPREb_");
        let kind = if album { Kind::Album } else { Kind::Playlist };
        Target::Link(Link::new(Source::Youtube, kind, id))
    };
    match address.parts[..] {
        // The song counts, even if it was opened from a list.
        ["watch"] => match (address.parameter("v"), address.parameter("list")) {
            (Some(id), _) if is_video(id) => Some(video(id)),
            (None, Some(id)) => Some(list(id)),
            _ => None,
        },
        ["playlist"] => address.parameter("list").map(list),
        ["shorts" | "live" | "embed" | "v", id] if is_video(id) => Some(video(id)),
        ["browse", id] if plain(id) && id.starts_with("MPREb_") => Some(list(id)),
        // A playlist by its other name.
        ["browse", id] if plain(id) && id.starts_with("VL") => Some(list(&id[2..])),
        _ => None,
    }
    .ok_or(LinkError::Unsupported)
}

fn soundcloud(address: &Address) -> Result<Target, LinkError> {
    const PAGES: [&str; 12] = [
        "discover",
        "search",
        "you",
        "charts",
        "stream",
        "pages",
        "upload",
        "settings",
        "messages",
        "notifications",
        "terms-of-use",
        "feed",
    ];
    const LISTS: [&str; 10] = [
        "sets",
        "albums",
        "tracks",
        "likes",
        "reposts",
        "followers",
        "following",
        "comments",
        "popular-tracks",
        "recommended",
    ];
    let secret = |part: &str| part.starts_with("s-");
    let kind = match address.parts[..] {
        [user, _, ..] if PAGES.contains(&user) => None,
        [_, "sets", _] => Some(Kind::Playlist),
        [_, "sets", _, key] if secret(key) => Some(Kind::Playlist),
        [_, name] if !LISTS.contains(&name) => Some(Kind::Track),
        [_, name, key] if !LISTS.contains(&name) && secret(key) => Some(Kind::Track),
        _ => None,
    };
    match kind {
        Some(kind) if address.parts.iter().all(|p| plain(p)) => {
            Ok(Target::Link(Link::new(Source::Soundcloud, kind, address.parts.join("/"))))
        }
        _ => Err(LinkError::Unsupported),
    }
}

/// Finds out where a short link leads. `next` asks one address for the one that it redirects to.
/// Only addresses of known sites are asked.
pub fn follow<E: From<LinkError>>(
    short: String,
    next: &mut dyn FnMut(&str) -> Result<Option<String>, E>,
) -> Result<Link, E> {
    let mut address = short;
    for _ in 0..REDIRECTS {
        let Some(to) = next(&address)? else { break };
        match read(&to) {
            Ok(Target::Link(link)) => return Ok(link),
            Ok(Target::Short(to)) => address = to,
            Ok(_) | Err(_) => break,
        }
    }
    Err(LinkError::Lost.into())
}

/// Whether an address can belong to a server on the Internet.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_documentation()
                || ip.is_multicast()
                || a == 0
                || a >= 240
                // Shared by the customers of a provider, and used by private networks like Tailscale.
                || (a == 100 && (64..128).contains(&b))
                || (a, b, c) == (192, 0, 0)
                || (a == 198 && (18..20).contains(&b)))
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            let inner = |high: u16, low: u16| {
                let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
                is_public(Ipv4Addr::new(a, b, c, d).into())
            };
            if let Some(v4) = ip.to_ipv4_mapped() {
                return is_public(v4.into());
            }
            match s {
                // Addresses that hold one of the other kind.
                [0x64, 0xff9b, 0, 0, 0, 0, high, low] | [0x2002, high, low, ..] => inner(high, low),
                [0x2001, 0xdb8, ..] | [0x2001, 0, ..] => false,
                // Only this part is in use on the Internet.
                _ => s[0] & 0xe000 == 0x2000 && ip != Ipv6Addr::UNSPECIFIED,
            }
        }
    }
}

/// Refuses an address of another site that is not on the Internet. Asks the DNS, so this can take a
/// while. yt-dlp looks the name up again and follows redirects, so this is no complete protection.
pub fn check_site(url: &str) -> Result<(), LinkError> {
    let uri: Uri = url.parse().map_err(|_| LinkError::Invalid)?;
    let host = uri.host().ok_or(LinkError::Invalid)?;
    let port = uri.port_u16().unwrap_or(443);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let found = (host, port).to_socket_addrs().map_err(|_| LinkError::Invalid)?;
    let mut any = false;
    for address in found {
        if !is_public(address.ip()) {
            return Err(LinkError::Private);
        }
        any = true;
    }
    if any { Ok(()) } else { Err(LinkError::Invalid) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(text: &str) -> (Source, Kind, String) {
        match read(text) {
            Ok(Target::Link(l)) => (l.source, l.kind, l.url()),
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn links_become_new_addresses() {
        use Kind::*;
        use Source::*;
        let video = "https://www.youtube.com/watch?v=4D7u5KF7SP8";
        for text in [
            "https://www.youtube.com/watch?v=4D7u5KF7SP8",
            " https://music.youtube.com/watch?v=4D7u5KF7SP8&list=RDAMVM4D7u5KF7SP8&si=x%20y ",
            "http://m.youtube.com/watch?app=desktop&v=4D7u5KF7SP8#t=10",
            "https://youtu.be/4D7u5KF7SP8?si=abc",
            "youtu.be/4D7u5KF7SP8",
            "youtube.com/shorts/4D7u5KF7SP8",
            "https://WWW.YouTube.com./embed/4D7u5KF7SP8",
        ] {
            assert_eq!(link(text), (Youtube, Track, video.into()), "{text}");
        }
        for (text, source, kind, url) in [
            (
                "https://www.youtube.com/playlist?list=PLFgq-uL_59&playnext=1",
                Youtube,
                Playlist,
                "https://www.youtube.com/playlist?list=PLFgq-uL_59",
            ),
            (
                "https://music.youtube.com/playlist?list=OLAK5uy_abc",
                Youtube,
                Album,
                "https://www.youtube.com/playlist?list=OLAK5uy_abc",
            ),
            (
                "https://music.youtube.com/browse/MPREb_x1",
                Youtube,
                Album,
                "https://music.youtube.com/browse/MPREb_x1",
            ),
            (
                "https://m.soundcloud.com/some-one/a_song?in=x/sets/y&utm_source=z",
                Soundcloud,
                Track,
                "https://soundcloud.com/some-one/a_song",
            ),
            (
                "https://soundcloud.com/some-one/sets/best/s-AbC",
                Soundcloud,
                Playlist,
                "https://soundcloud.com/some-one/sets/best/s-AbC",
            ),
            (
                "https://open.spotify.com/intl-es/track/5sNESr6pQfIhL3krM8CtZn?si=x",
                Spotify,
                Track,
                "https://open.spotify.com/track/5sNESr6pQfIhL3krM8CtZn",
            ),
            (
                "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M",
                Spotify,
                Playlist,
                "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
            ),
            (
                "open.spotify.com/user/somebody/playlist/37i9dQZF1DXcBWIGoYBM5M",
                Spotify,
                Playlist,
                "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
            ),
            (
                "https://www.deezer.com/es/album/302127",
                Deezer,
                Album,
                "https://www.deezer.com/album/302127",
            ),
        ] {
            assert_eq!(link(text), (source, kind, url.into()), "{text}");
        }
    }

    #[test]
    fn what_is_no_song_or_list_is_refused() {
        for text in [
            "https://www.youtube.com/@somebody",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/watch?v=4D7u5KF7SP8%0a",
            "https://www.youtube.com/",
            "https://soundcloud.com/some-one",
            "https://soundcloud.com/some-one/likes",
            "https://soundcloud.com/discover/sets/x",
            "https://soundcloud.com/a/b%2f..%2fc",
            "https://on.soundcloud.com/a/b",
            "https://open.spotify.com/artist/3nFkdlSjzX9mRTtwJOzDYB",
            "https://open.spotify.com/track/short",
            "https://open.spotify.com/episode/5sNESr6pQfIhL3krM8CtZn",
            "spotify:artist:3nFkdlSjzX9mRTtwJOzDYB",
            "https://www.deezer.com/artist/27",
            "https://www.deezer.com/track/12a",
        ] {
            assert_eq!(read(text), Err(LinkError::Unsupported), "{text}");
        }
        for text in [
            "file:///etc/passwd",
            "ftp://youtube.com/watch?v=4D7u5KF7SP8",
            "https://youtube.com@evil.test/watch?v=4D7u5KF7SP8",
            "https://user:secret@example.com/",
            "https://",
            "a\nb",
        ] {
            assert_eq!(read(text), Err(LinkError::Invalid), "{text}");
        }
        assert_eq!(read("  "), Err(LinkError::Empty));
    }

    #[test]
    fn other_sites_and_words_are_told_apart() {
        for text in [
            "https://youtube.com.evil.test/watch?v=4D7u5KF7SP8",
            "https://notyoutube.com/watch?v=4D7u5KF7SP8",
            "http://127.0.0.1:8000/x",
        ] {
            assert_eq!(read(text), Ok(Target::Site(text.into())));
        }
        let site = read("https://example.com/música?q=1").unwrap();
        assert_eq!(site, Target::Site("https://example.com/m%C3%BAsica?q=1".into()));
        for text in ["daft punk get lucky", "AC/DC", "example.com", "Re: Stacks", "--exec x"] {
            assert_eq!(read(text), Ok(Target::Search(text.into())));
        }
    }

    #[test]
    fn short_links_stay_within_known_sites() {
        let short = |text: &str| match read(text) {
            Ok(Target::Short(s)) => s,
            other => panic!("{other:?}"),
        };
        let start = short("https://on.soundcloud.com/AbC?x=1");
        let lead = |to: &'static str| {
            let mut asked = 0;
            let found = follow::<LinkError>(start.clone(), &mut |_| {
                asked += 1;
                Ok(Some(to.to_owned()))
            });
            (found.map(|l| l.url()), asked)
        };
        let good = "https://soundcloud.com/a/b?si=1";
        assert_eq!(lead(good), (Ok("https://soundcloud.com/a/b".into()), 1));
        assert_eq!(lead("https://evil.test/a/b"), (Err(LinkError::Lost), 1));
        assert_eq!(lead("https://on.soundcloud.com/again"), (Err(LinkError::Lost), 3));
        assert_eq!(follow(start.clone(), &mut |_| Ok(None)), Err(LinkError::Lost));
    }

    #[test]
    fn private_networks_are_refused() {
        for ip in [
            "10.0.0.1",
            "172.16.5.4",
            "192.168.1.1",
            "127.0.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.100.100.100",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "::ffff:192.168.1.1",
            "64:ff9b::a00:1",
            "2002:c0a8:101::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "172.32.0.1", "100.128.0.1", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        assert_eq!(check_site("http://127.0.0.1:8000/x"), Err(LinkError::Private));
        assert_eq!(check_site("http://[::1]/x"), Err(LinkError::Private));
        assert_eq!(check_site("http://localhost/x"), Err(LinkError::Private));
    }
}
