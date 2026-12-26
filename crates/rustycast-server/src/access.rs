//! Who may connect: real addresses behind proxies, address lists and country rules.

use std::net::{IpAddr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use ipnet::IpNet;
use rustycast_store::{AccessPolicy, CountryMode};
use serde::Serialize;
use utoipa::ToSchema;

/// `::ffff:10.0.0.1` is an IPv4 address in disguise.
pub fn normalize(ip: IpAddr) -> IpAddr {
    ip.to_canonical()
}

/// Accepts a single address or a network in CIDR notation.
pub fn parse_network(text: &str) -> Result<IpNet, String> {
    let text = text.trim();
    let net = match text.parse::<IpNet>() {
        Ok(net) => net,
        Err(_) => IpNet::from(
            text.parse::<IpAddr>()
                .map_err(|_| format!("`{text}` is not an IP address or network"))?,
        ),
    };
    // Write mapped networks the way addresses are compared.
    if let IpNet::V6(v6) = net
        && let Some(v4) = v6.addr().to_ipv4_mapped()
        && v6.prefix_len() >= 96
    {
        return Ok(IpNet::new(v4.into(), v6.prefix_len() - 96).expect("at most 32").trunc());
    }
    Ok(net.trunc())
}

pub fn parse_networks(list: &[String]) -> Result<Vec<IpNet>, String> {
    list.iter().map(|t| parse_network(t)).collect()
}

pub fn contains(nets: &[IpNet], ip: IpAddr) -> bool {
    let ip = normalize(ip);
    nets.iter().any(|n| n.contains(&ip))
}

/// Addresses that never appear on the internet and therefore have no country.
pub fn is_private(ip: IpAddr) -> bool {
    match normalize(ip) {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                // Carrier-grade NAT, also used by Tailscale.
                || (a == 100 && (64..128).contains(&b))
        }
        IpAddr::V6(v6) => {
            v6 == Ipv6Addr::LOCALHOST || v6.is_unique_local() || v6.is_unicast_link_local()
        }
    }
}

/// Walks the chain of proxies from the nearest to the farthest, and stops at the first address
/// that is not a declared proxy. Whatever a client writes into the header itself is beyond that
/// point and has no effect.
pub fn real_ip<'a>(
    peer: IpAddr,
    forwarded: impl DoubleEndedIterator<Item = &'a str>,
    trusted: &[IpNet],
) -> IpAddr {
    let mut ip = normalize(peer);
    for hop in forwarded.rev().map(str::trim) {
        if !contains(trusted, ip) {
            break;
        }
        // Some proxies add the port, and brackets around IPv6.
        let parsed = hop
            .parse::<IpAddr>()
            .or_else(|_| hop.trim_matches(['[', ']']).parse())
            .or_else(|_| hop.parse::<std::net::SocketAddr>().map(|a| a.ip()));
        match parsed {
            Ok(next) => ip = normalize(next),
            Err(_) => break,
        }
    }
    ip
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Allowed,
    /// The address is on the block list.
    Blocked,
    /// Only listed addresses may enter.
    NotListed,
    CountryNotAllowed,
    /// There are country rules, but the country cannot be determined.
    CountryUnknown,
}

/// A policy that has been checked and prepared for fast evaluation.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    block: Vec<IpNet>,
    allow: Vec<IpNet>,
    exclusive: bool,
    mode: CountryMode,
    countries: Vec<String>,
}

impl Rules {
    pub fn new(policy: &AccessPolicy) -> Result<Self, String> {
        let countries: Vec<String> =
            policy.countries.iter().map(|c| c.trim().to_ascii_uppercase()).collect();
        if let Some(bad) =
            countries.iter().find(|c| c.len() != 2 || !c.bytes().all(|b| b.is_ascii_uppercase()))
        {
            return Err(format!("`{bad}` is not a two-letter country code"));
        }
        if policy.country_mode == CountryMode::Allow && countries.is_empty() {
            return Err("the list of allowed countries is empty".into());
        }
        Ok(Self {
            block: parse_networks(&policy.block)?,
            allow: parse_networks(&policy.allow)?,
            exclusive: policy.exclusive,
            mode: policy.country_mode,
            countries,
        })
    }

    pub fn is_open(&self) -> bool {
        self.block.is_empty() && !self.exclusive && self.mode == CountryMode::Off
    }

    pub fn uses_countries(&self) -> bool {
        self.mode != CountryMode::Off
    }

    pub fn check(&self, ip: IpAddr, geo: &GeoIp) -> Verdict {
        if contains(&self.block, ip) {
            return Verdict::Blocked;
        }
        if contains(&self.allow, ip) {
            return Verdict::Allowed;
        }
        if self.exclusive {
            return Verdict::NotListed;
        }
        if self.mode == CountryMode::Off || is_private(ip) {
            return Verdict::Allowed;
        }
        if !geo.is_loaded() {
            return Verdict::CountryUnknown;
        }
        let country = geo.country(ip);
        let listed = country.as_ref().is_some_and(|c| self.countries.contains(c));
        match (self.mode, country.is_some(), listed) {
            (CountryMode::Allow, true, true) | (CountryMode::Block, _, false) => Verdict::Allowed,
            (CountryMode::Allow, false, _) => Verdict::CountryUnknown,
            _ => Verdict::CountryNotAllowed,
        }
    }
}

type Reader = maxminddb::Reader<Vec<u8>>;

/// Country lookup with a local database. No address ever leaves the server.
pub struct GeoIp {
    path: PathBuf,
    reader: RwLock<Option<Arc<Reader>>>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct GeoIpInfo {
    /// For example `DBIP-Country-Lite`.
    pub database: String,
    /// When the data was published, in seconds since 1970.
    pub built_at: i64,
}

impl GeoIp {
    pub fn new(path: PathBuf) -> Self {
        let geo = Self { path, reader: RwLock::new(None) };
        if geo.path.exists()
            && let Err(e) = geo.reload()
        {
            tracing::error!("GeoIP database: {e}");
        }
        geo
    }

    fn open(path: &Path) -> Result<Reader, String> {
        let reader = Reader::open_readfile(path).map_err(|e| e.to_string())?;
        // Fails for databases of another kind, such as ASN.
        let known: Option<String> = lookup(&reader, IpAddr::from([8, 8, 8, 8]));
        if known.is_none() {
            return Err("this database does not contain countries".into());
        }
        Ok(reader)
    }

    fn reload(&self) -> Result<(), String> {
        let reader = Self::open(&self.path)?;
        *self.reader.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(reader));
        Ok(())
    }

    /// Puts a new database into service after checking it.
    pub fn install(&self, data: &[u8]) -> Result<(), String> {
        let new = self.path.with_extension("new");
        std::fs::write(&new, data).map_err(|e| e.to_string())?;
        if let Err(e) = Self::open(&new) {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
        std::fs::rename(&new, &self.path).map_err(|e| e.to_string())?;
        self.reload()
    }

    fn reader(&self) -> Option<Arc<Reader>> {
        self.reader.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn is_loaded(&self) -> bool {
        self.reader().is_some()
    }

    pub fn info(&self) -> Option<GeoIpInfo> {
        let reader = self.reader()?;
        let meta = reader.metadata();
        Some(GeoIpInfo { database: meta.database_type.clone(), built_at: meta.build_epoch as i64 })
    }

    pub fn country(&self, ip: IpAddr) -> Option<String> {
        if is_private(ip) {
            return None;
        }
        lookup(&*self.reader()?, normalize(ip))
    }
}

fn lookup(reader: &Reader, ip: IpAddr) -> Option<String> {
    let result = reader.lookup(ip).ok()?;
    let path = [maxminddb::PathElement::Key("country"), maxminddb::PathElement::Key("iso_code")];
    result.decode_path::<String>(&path).ok()?
}

/// Address of the current DB-IP Lite database. It is published every month under CC BY 4.0.
pub fn dbip_url(month: &str) -> String {
    format!("https://download.db-ip.com/free/dbip-country-lite-{month}.mmdb.gz")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn nets(list: &[&str]) -> Vec<IpNet> {
        list.iter().map(|t| parse_network(t).unwrap()).collect()
    }

    #[test]
    fn forwarded_addresses_cannot_be_forged() {
        let trusted = nets(&["10.0.0.0/8", "::1"]);
        let real = |peer: &str, chain: &str| {
            let hops: Vec<&str> = chain.split(',').filter(|h| !h.is_empty()).collect();
            real_ip(ip(peer), hops.into_iter(), &trusted).to_string()
        };
        // Direct connections: the header is ignored.
        assert_eq!(real("203.0.113.9", "1.2.3.4"), "203.0.113.9");
        assert_eq!(real("10.0.0.2", "198.51.100.7"), "198.51.100.7");
        // The client sent "1.2.3.4" itself; the proxy appended the true address.
        assert_eq!(real("10.0.0.2", "1.2.3.4, 198.51.100.7"), "198.51.100.7");
        // Two proxies.
        assert_eq!(real("10.0.0.2", "1.2.3.4, 198.51.100.7, 10.0.0.3"), "198.51.100.7");
        assert_eq!(real("::ffff:10.0.0.2", "[2001:db8::5]:4711"), "2001:db8::5");
        assert_eq!(real("10.0.0.2", "198.51.100.7:8123"), "198.51.100.7");
        assert_eq!(real("10.0.0.2", "garbage"), "10.0.0.2");
        assert_eq!(real("10.0.0.2", ""), "10.0.0.2");
    }

    #[test]
    fn the_order_of_the_rules() {
        let geo = GeoIp::new("/nonexistent".into());
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut p = AccessPolicy { block: list(&["192.168.1.66"]), ..Default::default() };
        let check = |p: &AccessPolicy, a: &str| Rules::new(p).unwrap().check(ip(a), &geo);
        assert_eq!(check(&p, "192.168.1.66"), Verdict::Blocked);
        assert_eq!(check(&p, "::ffff:192.168.1.66"), Verdict::Blocked);
        assert_eq!(check(&p, "8.8.8.8"), Verdict::Allowed);

        p.allow = list(&["192.168.0.0/16", "2001:db8::/32"]);
        p.exclusive = true;
        assert_eq!(check(&p, "192.168.1.66"), Verdict::Blocked, "the block list comes first");
        assert_eq!(check(&p, "192.168.7.7"), Verdict::Allowed);
        assert_eq!(check(&p, "2001:db8::1"), Verdict::Allowed);
        assert_eq!(check(&p, "10.0.0.1"), Verdict::NotListed);

        p.exclusive = false;
        (p.country_mode, p.countries) = (CountryMode::Allow, list(&["cr"]));
        assert_eq!(check(&p, "10.0.0.1"), Verdict::Allowed, "private addresses have no country");
        assert_eq!(check(&p, "8.8.8.8"), Verdict::CountryUnknown, "no database: closed, not open");
        p.country_mode = CountryMode::Block;
        assert_eq!(check(&p, "8.8.8.8"), Verdict::CountryUnknown);

        p.countries = list(&["Costa Rica"]);
        assert!(Rules::new(&p).is_err());
        p = AccessPolicy { block: list(&["10.0.0.0/40"]), ..Default::default() };
        assert!(Rules::new(&p).is_err());
    }

    #[test]
    fn mapped_networks_match_ipv4() {
        assert_eq!(parse_network("::ffff:10.1.0.0/112").unwrap().to_string(), "10.1.0.0/16");
        assert_eq!(parse_network(" 10.1.2.3/8 ").unwrap().to_string(), "10.0.0.0/8");
        assert!(
            is_private(ip("100.100.1.1"))
                && is_private(ip("fd00::1"))
                && !is_private(ip("100.1.1.1"))
        );
    }
}
