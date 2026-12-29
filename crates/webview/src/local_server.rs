//! The error page of an address on this computer where no server runs (`localhost:3000` before the
//! developer started it): it says so, and the page opens by itself once the server answers.
//! Chromium tries again too, but after a minute only every few minutes.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::Duration;

/// How often to look whether the server is there.
pub(crate) const LOOK_EVERY: Duration = Duration::from_secs(1);

/// A server on this computer that refused the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalServer {
    /// The page that did not load, as Chromium spells it.
    pub(crate) url: String,
    /// Host and port as the address shows them.
    name: String,
    addresses: Vec<SocketAddr>,
}

impl LocalServer {
    /// The server of `page`, if that is this computer. Names resolve like in Chromium: `localhost`
    /// and everything below it is this computer, without a DNS request.
    pub(crate) fn of(page: &str) -> Option<LocalServer> {
        let url = url::Url::parse(page).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let port = url.port_or_known_default()?;
        let ips: Vec<IpAddr> = match url.host()? {
            url::Host::Ipv4(ip) if ip.is_loopback() => vec![ip.into()],
            url::Host::Ipv6(ip) if ip.is_loopback() => vec![ip.into()],
            url::Host::Domain(name) if name == "localhost" || name.ends_with(".localhost") => {
                vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]
            }
            _ => return None,
        };
        let host = url.host_str()?;
        Some(LocalServer {
            url: page.to_owned(),
            name: match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            },
            addresses: ips.into_iter().map(|ip| (ip, port).into()).collect(),
        })
    }

    /// Whether something accepts connections there now.
    pub(crate) fn answers(&self) -> bool {
        self.addresses
            .iter()
            .any(|address| TcpStream::connect_timeout(address, LOOK_EVERY).is_ok())
    }

    /// Puts the message into Chromium's error page. A website is left alone: it cannot change its
    /// `location`.
    pub(crate) fn script(&self) -> String {
        let title = serde_json::Value::from(format!("Nothing is running at {}", self.name));
        format!(
            "if (location.protocol === 'chrome-error:') {{ \
             const put = (where, text) => {{ \
             const e = document.querySelector(where); if (e) e.textContent = text; }}; \
             put('#main-message h1', {title}); \
             put('#main-message p', 'Start the server, and the page opens by itself.'); \
             for (const id of ['suggestions-list', 'details-button']) \
             document.getElementById(id)?.style.setProperty('display', 'none'); }}"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_of_this_computer() {
        let name = |url: &str| LocalServer::of(url).map(|s| s.name);
        for (url, shown) in [
            ("http://localhost:3000/a?b", "localhost:3000"),
            ("http://shop.localhost:8080/", "shop.localhost:8080"),
            ("https://localhost/", "localhost"),
            ("http://127.0.0.1:5173/", "127.0.0.1:5173"),
            ("http://[::1]:5173/", "[::1]:5173"),
        ] {
            assert_eq!(name(url).as_deref(), Some(shown), "{url}");
        }
        for url in [
            "http://localhost.example.org:3000/",
            "http://notlocalhost:3000/",
            "http://192.168.0.2:3000/",
            "https://example.org/",
            "file:///tmp/a.html",
            "",
        ] {
            assert_eq!(name(url), None, "{url}");
        }
        let ports = |url: &str| LocalServer::of(url).unwrap().addresses[0].port();
        assert_eq!(ports("http://localhost/"), 80);
        assert_eq!(ports("https://localhost/"), 443);
    }

    #[test]
    fn answers_once_a_server_listens() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = LocalServer::of(&format!("http://localhost:{port}/")).unwrap();
        assert!(server.answers());
        drop(listener);
        assert!(!server.answers());
    }
}
