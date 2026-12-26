# On the Internet

RustyCast speaks plain HTTP. To make it reachable from outside, put a reverse proxy in front of it that provides HTTPS.

1. Point the name, for example `radio.example.com`, to your proxy.
2. Configure the proxy. There are tested examples for [Caddy](../deploy/proxy/Caddyfile) and [nginx](../deploy/proxy/nginx.conf). Both show how to publish only the streams and the player and keep the panel inside your network.
3. In RustyCast, under Administration > Server, enter the public address `https://radio.example.com`, and the address of the proxy as a trusted proxy.

**Do not skip the trusted proxy.** Without it, all listeners seem to have the address of the proxy, and rules by address or country cannot work. RustyCast shows an alert when it notices this. Only add proxies that you control, because their information about addresses is believed.

## What a proxy has to do

- Send `X-Forwarded-For`, `X-Forwarded-Proto` and `X-Forwarded-Host`, and not pass on what a visitor sent under these names.
- Pass on WebSockets, for `/api/v1/events`.
- Not collect the answers under `/listen/` before sending them, and not end them after a time. They last as long as somebody listens.
- Accept uploads of 32 MB.

**Traefik** does this without special settings. Its address on the Docker network goes into the trusted proxies.

**Cloudflare:** add the [address ranges of Cloudflare](https://www.cloudflare.com/ips/) to the trusted proxies, or the address of `cloudflared` if you use a tunnel. Check their terms before sending much audio through the proxy, and use HLS, because its short files suit such a network better than endless streams.

These two were not tested with this version.

## Who may listen

Each station has rules under Listeners. They are checked in this order:

1. Blocked addresses are rejected.
2. Allowed addresses are accepted.
3. If only allowed addresses may listen, everybody else is rejected.
4. Addresses of the local network are accepted, because they have no country.
5. The rules for countries decide. If the country is unknown and only certain countries are allowed, the address is rejected.

The rules apply to streams, HLS, the player, covers and requests. A change also disconnects current listeners who are no longer allowed. For countries, RustyCast needs a database, which you can download or upload in the panel.

There are also a limit for listeners, a limit per address, and a secret that has to be part of the address of the stream. The panel itself has its own rules under Administration > Server.

Somebody with a VPN can appear to be in another country. The rules keep out most visitors, but they do not replace a contract about broadcasting rights.
