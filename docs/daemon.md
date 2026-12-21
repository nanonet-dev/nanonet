# HTTP daemon API

`nanonet serve --listen 127.0.0.1:8080` runs a lightweight HTTP/1.1 JSON
control plane. Labs are owned by the daemon; deleting a lab or stopping the
daemon tears its resources down.

All responses are JSON. Errors use the shape `{"error": "..."}` with an
appropriate 4xx/5xx status.

## Endpoints

| Method | Path | Description |
|---|---|---|
| `GET` | `/health` | Liveness and version |
| `GET` | `/labs` | List deployed labs |
| `POST` | `/labs` | Deploy a topology (request body is YAML; optional `X-Lab-Id` header) |
| `GET` | `/labs/:id` | Lab metadata and links |
| `DELETE` | `/labs/:id` | Tear down and remove a lab |
| `GET` | `/labs/:id/stats` | Per-link-endpoint counters |
| `POST` | `/labs/:id/exec` | Run a shell command in a host namespace |
| `POST` | `/labs/:id/links` | Change link state or shaping |
| `POST` | `/labs/:id/scenario` | Run a scenario YAML and return check results |
| `POST` | `/labs/:id/artifacts` | Write metadata/topology/stats artifacts |

### Deploy a lab

```bash
curl -sS -X POST http://127.0.0.1:8080/labs \
  -H 'Content-Type: application/yaml' \
  --data-binary @examples/topology.yaml
```

Response (`201 Created`):

```json
{"id":"example","hosts":3,"switches":2,"links":4,"topology_hash":"..."}
```

### Run a command

```bash
curl -sS -X POST http://127.0.0.1:8080/labs/example/exec \
  -H 'Content-Type: application/json' \
  -d '{"host":"h1","command":"ping -c 1 10.0.0.2"}'
```

### Change a link

```bash
curl -sS -X POST http://127.0.0.1:8080/labs/example/links \
  -H 'Content-Type: application/json' \
  -d '{"a":"h1","b":"s1","params":"delay=20ms,rev_delay=5ms,loss=1"}'
```

Use `state` instead of `params` to set `up`, `down` or `clear`.

### Run a scenario

```bash
curl -sS -X POST http://127.0.0.1:8080/labs/example/scenario \
  -H 'Content-Type: application/yaml' \
  --data-binary @examples/scenario.yaml
```

### Collect artifacts

```bash
curl -sS -X POST http://127.0.0.1:8080/labs/example/artifacts \
  -H 'Content-Type: application/json' \
  -d '{"dir":"/tmp/nanonet-artifacts"}'
```

## Deployment notes

Use `packaging/nanonet.service` as a starting systemd unit. Bind the daemon to
localhost or a trusted management network; the API runs commands in host
namespaces and can create arbitrary links and namespaces.
