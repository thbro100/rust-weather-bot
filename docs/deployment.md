# Deployment

This Compose stack runs the weather service and a private ntfy server on a
Linux x86-64 Docker host. ntfy is reachable only on the Compose application
network and the existing external Caddy network; Compose publishes no host
ports. Caddy terminates public HTTPS. This guide prepares the stack but does
not change the host's Docker, DNS, Caddy, or phone configuration.

**Verification status (2026-12-14):** Windows offline Rust checks passed.
No Docker executable was available, so the safe Compose validation and app
image build remain unverified. WSL reports no registered distribution, so
Linux x86-64 Rust checks remain unverified. Live provider field/timestamp
coverage, ntfy ACLs, Caddy/Cloudflare routing, and Android receipt remain open.

On a Docker host, validate the configuration and build without starting
services or changing networks or volumes. These commands use dummy values and
the safe example file; the quiet validation does not print a token:

```sh
NTFY_TOKEN=dummy-token NTFY_TOPIC=dummy-topic NTFY_PUBLIC_URL=https://ntfy.example.invalid CADDY_NETWORK=caddy docker compose --env-file .env.example config --quiet
NTFY_TOKEN=dummy-token NTFY_TOPIC=dummy-topic NTFY_PUBLIC_URL=https://ntfy.example.invalid CADDY_NETWORK=caddy docker compose --env-file .env.example build app
```

## 1. Prepare the host

Install Docker Engine and the Docker Compose plugin on the Linux host. Copy the
repository there, then create the local settings file from the safe example:

```sh
cp .env.example .env
chmod 600 .env
```

Edit `.env` and set `NTFY_PUBLIC_URL` to the public HTTPS hostname, and
`CADDY_NETWORK` to the network already used by the Caddy container. Set
`NTFY_TOPIC` to a long, unique topic name. The topic is an identifier, not an
authentication secret. Keep `NTFY_TOKEN` empty for now. `.env` is excluded from
Git and the Docker build context.

Find the network used by Caddy with `docker network ls` and inspect it with
`docker network inspect <network>`. If Caddy is not already attached to a
shared user-defined network, create one with
`docker network create caddy` and connect the existing Caddy container using
`docker network connect caddy <caddy-container>`. Set `CADDY_NETWORK` to that
network's exact name. Do not remove or recreate the existing Caddy container
as part of this setup.

## 2. Provision separate ntfy identities

Start only ntfy before the application. This lets the administrator create
accounts while the empty publisher token is still invalid for the app:

```sh
docker compose up -d ntfy
docker compose exec -it ntfy ntfy user add weather-publisher
docker compose exec -it ntfy ntfy user add weather-phone
```

The CLI prompts for each password; enter distinct strong passwords
interactively. Do not put passwords in shell arguments. Grant each identity
access to only the one topic from `.env` (replace `window-weather` below if
you chose another value):

```sh
docker compose exec ntfy ntfy access weather-publisher window-weather write-only
docker compose exec ntfy ntfy access weather-phone window-weather read-only
docker compose exec ntfy ntfy access
```

Confirm that the publisher has `write-only`, the phone user has `read-only`,
and the default/anonymous access remains denied. ntfy access tokens inherit
their user's permissions, so the publisher token is scoped by the dedicated
publisher account's topic ACL.

Create a token for the publisher and capture the output in an ignored local
file so the token is not printed in the terminal transcript:

```sh
docker compose exec -T ntfy ntfy token add --label=window-weather-service weather-publisher > .ntfy-token-output
```

Open `.ntfy-token-output` in a private local editor, copy the token into the
`NTFY_TOKEN` line in `.env`, then securely remove the temporary output file.
Keep `.env` mode `600`; never commit or paste either file into logs or an agent
prompt. The service sends to ntfy over the private Compose network. The phone
uses its separate username and password over public HTTPS.

## 3. Route HTTPS through Caddy

Add a site to the existing Caddy configuration, replacing the example hostname
with the value in `NTFY_PUBLIC_URL`:

```caddyfile
ntfy.example.com {
    reverse_proxy window-weather-ntfy:80
}
```

The alias `window-weather-ntfy` is attached to the external network named by
`CADDY_NETWORK`. Caddy needs outbound access to the container's port 80 and its
usual inbound ports 80/443. Do not publish ntfy directly on the host. Caddy
handles HTTPS certificates and forwards requests to ntfy over the shared
Docker network. See the [Caddy reverse proxy documentation](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy).

In Cloudflare DNS, point the hostname at the host and use the existing
proxied-DNS setup. Set Cloudflare's SSL/TLS mode to **Full (strict)** so TLS
continues to Caddy. Do not cache ntfy requests or apply transformations that
buffer or rewrite streaming responses. Caddy streams server-sent events and
supports WebSockets; clients reconnect if a proxy or mobile network interrupts
a long-lived connection. Verify the stream through the real Cloudflare route
before relying on delivery. See [Cloudflare WebSockets](https://developers.cloudflare.com/network/websockets/).

## 4. Start and verify the stack

After `.env`, accounts, Caddy, and DNS are ready:

```sh
docker compose config --quiet
docker compose build
docker compose up -d
docker compose ps
docker compose logs --tail=100 app ntfy
```

Confirm both containers are running. Logs must not contain credentials,
tokens, or private subscription URLs. Check that anonymous access is denied
without sending a message or subscribing with credentials:

```sh
curl -i -X POST -d 'anonymous access check' https://ntfy.example.com/window-weather
curl -i 'https://ntfy.example.com/window-weather/json?poll=1'
```

Both requests should return an authorization failure (401 or 403). These
requests intentionally contain no authentication data. A successful response
means access control is misconfigured; stop and fix it before subscribing.

Use the explicit test command once the application is running:

```sh
docker compose exec app /usr/local/bin/window-weather-notifications test-notification
```

It sends a labeled test message and does not change recommendation or outage
state. The application persists proposed state before sending and checkpoints
each successful acceptance. A failed acknowledgement save or crash after
acceptance can cause a duplicate after restart. ntfy acceptance does not prove
a phone displayed the message. No new request starts in quiet hours; a request
already in flight may complete during them.

## 5. Subscribe on Android

In the ntfy Android app, add a server using the public `https://` hostname and
the exact topic from `.env`. When prompted, enter the `weather-phone` username
and its password. Do not use the publisher token or publisher identity on the
phone. Verify first on Wi-Fi, then turn Wi-Fi off and verify again over mobile
data.

Allow ntfy background activity and disable battery optimization for it (the
exact Android menu names depend on the device). Keep ntfy's instant delivery
subscription service enabled if timely delivery matters. A self-hosted server
does not use ntfy.sh's Firebase relay; Android maintains a connection to the
self-hosted server, so background restrictions and network interruptions can
delay delivery. The app may show a persistent service notification. See
[ntfy's phone setup and delivery notes](https://docs.ntfy.sh/subscribe/phone/).

This setup is for Android. Upstream forwarding is disabled, so it does not
provide ntfy's upstream-based iOS delivery.

## 6. Persistence, backup, and rollback

The Compose named volumes retain application state, ntfy's 12-hour message
cache, and ntfy users/ACLs across container replacement and ordinary
`docker compose down`. Back up all three volumes before upgrades or maintenance;
the auth volume contains password hashes and access-token data and must be
protected like a credential store. Inspect names with `docker volume ls` and
back up from the Docker host using your normal encrypted backup process.

For an application rollback, stop the stack, restore the previous Compose and
Dockerfile revision, then rebuild and start it:

```sh
docker compose down
# Restore the previous application revision and local .env, then:
docker compose build app
docker compose up -d
```

`docker compose down` preserves named volumes and does not remove the external
Caddy network. Do not use `docker compose down --volumes` for routine rollback;
that deletes the application's state, ntfy auth database, and cached messages.
If that destructive reset is ever intentional, make verified backups first.
