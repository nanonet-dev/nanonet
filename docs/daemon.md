# HTTP daemon

`nanonet serve` lets other programs deploy and control labs through a JSON API over
HTTP/1.1. Labs belong to the daemon: stopping it tears all of them down.

All responses are JSON. Errors use the shape `{"error": "..."}` with an
appropriate 4xx/5xx status.

The daemon handles one request at a time. A long command or scenario blocks all
others, including `/health`, until it finishes. Request bodies need a
`Content-Length` header and can be up to 4 MiB.

## Access

The API runs commands as the user running the daemon, normally root. Anyone who
can use it controls the machine, so access is always restricted.

### Unix socket (default)

The daemon listens on `/run/nanonet/nanonet.sock`, or `nanonet.sock` in
`NANONET_RUN_DIR`. Only the user running the daemon, and root, can connect:

```bash
sudo nanonet serve
sudo curl -sS --unix-socket /run/nanonet/nanonet.sock http://localhost/labs
```

Use `--listen unix:<path>` for another path.

### TCP with a token

TCP needs a file with a secret token of at least 16 characters that other users
cannot read:

```bash
sudo sh -c 'umask 077; openssl rand -hex 32 > /etc/nanonet-token'
sudo nanonet serve --listen 127.0.0.1:8080 --token-file /etc/nanonet-token
```

Every request, including `/health`, must send it. Others get `401`:

```bash
curl -sS -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8080/labs
```

Traffic is not encrypted, so anyone on the network path can read the token. For
remote access, keep the daemon on localhost and use an SSH tunnel or a TLS
reverse proxy.

### Upgrading from 0.1.4 or earlier

Those versions listened on `127.0.0.1:8080` without any access control, so web
pages and other local users could run commands through the API. Clients now have
to use the Unix socket or send a token, and existing `--listen <address>`
commands and service files need `--token-file`.

## Endpoints

| Method | Path | Description |
|---|---|---|
| `GET` | `/health` | Liveness and version |
| `GET` | `/labs` | List deployed labs |
| `POST` | `/labs` | Deploy a topology (request body is YAML) |
| `GET` | `/labs/:id` | Lab metadata and links |
| `DELETE` | `/labs/:id` | Tear down and remove a lab |
| `GET` | `/labs/:id/stats` | Per-link-endpoint counters |
| `POST` | `/labs/:id/exec` | Run a shell command in a host namespace |
| `POST` | `/labs/:id/links` | Change link state or shaping |
| `POST` | `/labs/:id/scenario` | Run a scenario YAML and return check results |
| `POST` | `/labs/:id/artifacts` | Write metadata/topology/stats artifacts |

### Deploy a lab

```bash
sudo curl -sS --unix-socket /run/nanonet/nanonet.sock \
  -X POST http://localhost/labs \
  -H 'Content-Type: application/yaml' \
  --data-binary @examples/topologies/basic.yaml
```

Response (`201 Created`):

```json
{"id":"basic","hosts":3,"switches":2,"links":4,"topology_hash":"..."}
```

The lab ID is the topology name. To choose another, for example to deploy the same
file twice, send an `X-Lab-Id` header. An ID already in use returns `409`.

### Run a command

```bash
sudo curl -sS --unix-socket /run/nanonet/nanonet.sock \
  -X POST http://localhost/labs/basic/exec \
  -H 'Content-Type: application/json' \
  -d '{"host":"h1","command":"ping -c 1 10.0.0.2"}'
```

```json
{"success":true,"code":0,"stdout":"PING 10.0.0.2 ...","stderr":""}
```

A command that fails still returns `200`; check `success` or `code`.

### Change a link

```bash
sudo curl -sS --unix-socket /run/nanonet/nanonet.sock \
  -X POST http://localhost/labs/basic/links \
  -H 'Content-Type: application/json' \
  -d '{"a":"h1","b":"s1","params":"delay=20ms,rev_delay=5ms,loss=1"}'
```

`params` takes a [link parameter spec](cli.md#link-parameter-specs). To enable or
disable the link or remove its shaping, send `"state":"up"`, `"down"` or `"clear"`
instead.

### Run a scenario

```bash
sudo curl -sS --unix-socket /run/nanonet/nanonet.sock \
  -X POST http://localhost/labs/basic/scenario \
  -H 'Content-Type: application/yaml' \
  --data-binary @examples/scenarios/link-impairment.yaml
```

```json
{"passed":true,"results":[{"name":"check 1: ping h1 -> h2","passed":true,"detail":"reachable"}]}
```

See [Experiments](experiments.md) for the format. Failed checks also return `200`.

### Collect artifacts

```bash
sudo curl -sS --unix-socket /run/nanonet/nanonet.sock \
  -X POST http://localhost/labs/basic/artifacts \
  -H 'Content-Type: application/json' \
  -d '{"dir":"/tmp/nanonet-artifacts"}'
```

The directory is created on the machine running the daemon.

### Delete a lab

```bash
sudo curl -sS --unix-socket /run/nanonet/nanonet.sock \
  -X DELETE http://localhost/labs/basic
```

## Run as a service

See [systemd service](operations.md#systemd-service).
