# Deploying the signaling server

The server (`rust/crates/dingbat-signaling`) is one static x86_64 Linux binary.
Nothing is installed to build it: CI builds it.

Placeholders: `<user>@<host>` the server, `<service>` its service unit, `<port>`
its port (`PORT` or the first argument), `<public-host>` the name the proxy
answers on.

## Get the binary

Every push to main that touches `rust/` or `web/signaling/` runs the `signaling`
job of the Rust workflow: unit tests, the static build (musl, profile
`signaling`), `server.test.mjs` against that very binary, then an artifact
`dingbat-signaling-x86_64-linux-musl-<commit>` holding `dingbat-signaling` and
`dingbat-signaling.sha256`.

```sh
gh run download <run-id> -n dingbat-signaling-x86_64-linux-musl-<commit> -D sig
cd sig && shasum -a 256 -c dingbat-signaling.sha256
scp dingbat-signaling <user>@<host>:/tmp/dingbat-signaling.new
```

## Replace it

On the host. `BIN` is the path the unit starts (`systemctl cat <service>`,
`ExecStart=`). The running binary stays beside the new one as `$BIN.prev`.

```sh
BIN=/path/from/ExecStart
sudo install -m 755 /tmp/dingbat-signaling.new "$BIN.new"
PORT=18790 "$BIN.new" & sleep 1; curl -s http://127.0.0.1:18790/; kill $!
sudo cp -p "$BIN" "$BIN.prev"
sudo mv "$BIN.new" "$BIN"
sudo systemctl restart <service>
```

The environment stays as it is: the Rust server reads the same variables as
`server.nim` (`SIGNAL_BIND`, `SIGNAL_ALLOWED_ORIGINS`, `SIGNAL_MIN_CLIENT`,
`GOOGLE_OAUTH_*`). It raises its own descriptor limit as far as the hard limit
allows (it wants about 4,000), so a `LimitNOFILE=` is only needed if the hard
limit is lower.

## Check it

```sh
journalctl -u <service> -n 3 --no-pager   # ... listening on ws://localhost:<port>
curl -s http://127.0.0.1:<port>/          # dingbat signaling server. Connect via WebSocket.
curl -s https://<public-host>/            # the same line, through the proxy
```

Then link two tabs online (a code, `paired`, a game running). A restart drops
the rooms open at that moment; clients redial on their own.

## Roll back

```sh
sudo mv "$BIN.prev" "$BIN" && sudo systemctl restart <service>
```

and check it as above.
