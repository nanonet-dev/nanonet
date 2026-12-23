//! Native Open vSwitch management through the OVSDB JSON-RPC protocol.
//!
//! This module speaks OVSDB directly over the Unix socket exposed by
//! `ovsdb-server`; it never spawns `ovs-vsctl`. OpenFlow is not part of OVSDB:
//! [`ofctl`] runs the optional `ovs-ofctl` tool for that.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::error::{Error, Result};

const DEFAULT_DB_SOCKET: &str = "/var/run/openvswitch/db.sock";
const FALLBACK_DB_SOCKET: &str = "/run/openvswitch/db.sock";
const DB_NAME: &str = "Open_vSwitch";
const OPENFLOW_SOCKET_TIMEOUT: Duration = Duration::from_secs(5);

pub fn default_socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("NANONET_OVS_DB_SOCK") {
        return PathBuf::from(path);
    }
    let primary = PathBuf::from(DEFAULT_DB_SOCKET);
    if primary.exists() {
        primary
    } else {
        PathBuf::from(FALLBACK_DB_SOCKET)
    }
}

pub struct OvsDb {
    writer: UnixStream,
    reader: UnixStream,
    buffer: Vec<u8>,
    next_id: u64,
}

impl OvsDb {
    pub fn connect() -> Result<Self> {
        Self::connect_at(&default_socket_path())
    }

    pub fn connect_at(path: &Path) -> Result<Self> {
        let stream = UnixStream::connect(path).map_err(|e| {
            Error::Config(format!(
                "cannot connect to OVSDB at {}: {e} (is Open vSwitch running?)",
                path.display()
            ))
        })?;
        let writer = stream.try_clone()?;
        Ok(Self {
            writer,
            reader: stream,
            buffer: Vec::new(),
            next_id: 1,
        })
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({
            "method": method,
            "params": params,
            "id": id,
        });
        let line = serde_json::to_string(&request)
            .map_err(|e| Error::Config(format!("cannot encode OVSDB request: {e}")))?;
        self.writer
            .write_all(line.as_bytes())
            .map_err(|e| Error::Config(format!("OVSDB write failed: {e}")))?;
        // OVSDB JSON-RPC over a stream is a sequence of JSON objects; the
        // server does not necessarily terminate each message with a newline.
        self.writer
            .write_all(b"\n")
            .map_err(|e| Error::Config(format!("OVSDB write failed: {e}")))?;
        self.writer
            .flush()
            .map_err(|e| Error::Config(format!("OVSDB flush failed: {e}")))?;
        loop {
            while let Some(length) = complete_json_length(&self.buffer) {
                let message: Vec<u8> = self.buffer.drain(..length).collect();
                let response: Value = serde_json::from_slice(&message)
                    .map_err(|e| Error::Config(format!("invalid OVSDB response: {e}")))?;
                if response.get("id").and_then(Value::as_u64) != Some(id) {
                    continue;
                }
                if let Some(error) = response.get("error")
                    && !error.is_null()
                {
                    let details = response
                        .get("details")
                        .map(|details| format!(" ({details})"))
                        .unwrap_or_default();
                    return Err(Error::Config(format!("OVSDB error: {error}{details}")));
                }
                return response.get("result").cloned().ok_or_else(|| {
                    Error::Config("OVSDB response is missing a result field".into())
                });
            }
            let mut chunk = [0u8; 4096];
            let bytes = self
                .reader
                .read(&mut chunk)
                .map_err(|e| Error::Config(format!("OVSDB read failed: {e}")))?;
            if bytes == 0 {
                return Err(Error::Config("OVSDB connection closed unexpectedly".into()));
            }
            self.buffer.extend_from_slice(&chunk[..bytes]);
        }
    }

    pub fn transact(&mut self, operations: Vec<Value>) -> Result<Vec<Value>> {
        let mut params = vec![json!(DB_NAME)];
        params.extend(operations);
        let result = self.call("transact", Value::Array(params))?;
        let results = result
            .as_array()
            .cloned()
            .ok_or_else(|| Error::Config("OVSDB transaction result is not an array".into()))?;
        for operation in &results {
            if let Some(error) = operation.get("error")
                && !error.is_null()
            {
                let details = operation
                    .get("details")
                    .map(|details| format!(" ({details})"))
                    .unwrap_or_default();
                return Err(Error::Config(format!(
                    "OVSDB transaction failed: {error}{details}"
                )));
            }
        }
        Ok(results)
    }
}

/// Return the length of the first complete JSON value in `buffer`, or `None`
/// if more bytes are required. OVSDB messages are objects, so brace matching
/// while respecting strings and escapes is sufficient for framing.
fn complete_json_length(buffer: &[u8]) -> Option<usize> {
    let start = buffer.iter().position(|byte| !byte.is_ascii_whitespace())?;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (index, byte) in buffer.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if *byte == b'\\' {
                escaped = true;
            } else if *byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match *byte {
            b'"' => in_string = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn uuid_value(uuid: &str) -> Value {
    json!(["uuid", uuid])
}

fn named_uuid(name: &str) -> Value {
    json!(["named-uuid", name])
}

fn set_value(values: Vec<Value>) -> Value {
    json!(["set", values])
}

fn empty_map() -> Value {
    json!(["map", []])
}

fn where_eq(column: &str, value: Value) -> Value {
    json!([[column, "==", value]])
}

fn parse_uuid(value: &Value) -> Option<String> {
    let array = value.as_array()?;
    if array.len() != 2 {
        return None;
    }
    let kind = array[0].as_str()?;
    if kind == "uuid" || kind == "named-uuid" {
        array[1].as_str().map(str::to_string)
    } else {
        None
    }
}

/// OVSDB encodes a set with exactly one element as the bare element.
fn parse_set(value: &Value) -> Vec<Value> {
    if parse_uuid(value).is_some() {
        return vec![value.clone()];
    }
    match value.as_array() {
        Some(array) if array.first().and_then(Value::as_str) == Some("set") => array
            .get(1)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        Some(array) => array.clone(),
        None if value.is_null() => Vec::new(),
        None => vec![value.clone()],
    }
}

fn parse_string_list(value: &Value) -> Vec<String> {
    parse_set(value)
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn parse_optional_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Array(array) if array.first().and_then(Value::as_str) == Some("set") => array
            .get(1)
            .and_then(Value::as_array)
            .and_then(|values| values.first())
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

fn parse_optional_u16(value: &Value) -> Option<u16> {
    if let Some(number) = value.as_u64() {
        return u16::try_from(number).ok();
    }
    None
}

fn parse_u16_set(value: &Value) -> Vec<u16> {
    parse_set(value)
        .iter()
        .filter_map(|item| item.as_u64())
        .filter_map(|number| u16::try_from(number).ok())
        .collect()
}

fn port_vlan_row(tag: Option<u16>, trunks: &[u16]) -> Result<Value> {
    if let Some(tag) = tag
        && tag > 4095
    {
        return Err(Error::Config(format!(
            "OVS VLAN tag {tag} is outside 0-4095"
        )));
    }
    if let Some(invalid) = trunks.iter().find(|vlan| **vlan > 4095) {
        return Err(Error::Config(format!(
            "OVS trunk VLAN {invalid} is outside 0-4095"
        )));
    }
    let mut row = Map::new();
    if let Some(tag) = tag {
        row.insert("tag".into(), json!(tag));
    } else {
        row.insert("tag".into(), set_value(Vec::new()));
    }
    row.insert(
        "trunks".into(),
        set_value(trunks.iter().map(|vlan| json!(vlan)).collect()),
    );
    Ok(Value::Object(row))
}

fn select(
    db: &mut OvsDb,
    table: &str,
    columns: &[&str],
    where_clause: Value,
) -> Result<Vec<Value>> {
    let operation = json!({
        "op": "select",
        "table": table,
        "where": where_clause,
        "columns": columns,
    });
    let results = db.transact(vec![operation])?;
    Ok(results
        .first()
        .and_then(|result| result.get("rows"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn open_vswitch_uuid(db: &mut OvsDb) -> Result<String> {
    let rows = select(db, "Open_vSwitch", &["_uuid"], json!([]))?;
    if let Some(uuid) = rows
        .first()
        .and_then(|row| row.get("_uuid"))
        .and_then(parse_uuid)
    {
        return Ok(uuid);
    }
    let results = db.transact(vec![json!({
        "op": "insert",
        "table": "Open_vSwitch",
        "row": {},
    })])?;
    results
        .first()
        .and_then(|result| result.get("uuid"))
        .and_then(parse_uuid)
        .ok_or_else(|| Error::Config("failed to create Open_vSwitch root row".into()))
}

fn bump_cfg_op(ovs_uuid: &str) -> Value {
    json!({
        "op": "mutate",
        "table": "Open_vSwitch",
        "where": where_eq("_uuid", uuid_value(ovs_uuid)),
        "mutations": [["next_cfg", "+=", 1]],
    })
}

fn find_uuid_by_name(db: &mut OvsDb, table: &str, name: &str) -> Result<Option<String>> {
    let rows = select(db, table, &["_uuid"], where_eq("name", json!(name)))?;
    Ok(rows
        .first()
        .and_then(|row| row.get("_uuid"))
        .and_then(parse_uuid))
}

fn delete_by_uuid(table: &str, uuid: &str) -> Value {
    json!({
        "op": "delete",
        "table": table,
        "where": where_eq("_uuid", uuid_value(uuid)),
    })
}

pub fn list_bridges() -> Result<Vec<String>> {
    let mut db = OvsDb::connect()?;
    let rows = select(&mut db, "Bridge", &["name"], json!([]))?;
    let mut names: Vec<String> = rows
        .iter()
        .filter_map(|row| row.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    names.sort();
    Ok(names)
}

pub fn bridge_exists(name: &str) -> Result<bool> {
    let mut db = OvsDb::connect()?;
    Ok(find_uuid_by_name(&mut db, "Bridge", name)?.is_some())
}

pub fn create_bridge(name: &str, controller: Option<&str>) -> Result<()> {
    create_bridge_with_dpid(name, controller, None)
}

/// Create a bridge with a fixed OpenFlow datapath ID. OVS picks one if `dpid`
/// is `None`.
pub fn create_bridge_with_dpid(
    name: &str,
    controller: Option<&str>,
    dpid: Option<u64>,
) -> Result<()> {
    let mut db = OvsDb::connect()?;
    if find_uuid_by_name(&mut db, "Bridge", name)?.is_some() {
        return Err(Error::Config(format!("OVS bridge '{name}' already exists")));
    }
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    let mut operations = Vec::new();
    let mut controller_ref = None;
    if let Some(target) = controller {
        operations.push(json!({
            "op": "insert",
            "table": "Controller",
            "uuid-name": "controller",
            "row": {"target": target},
        }));
        controller_ref = Some(named_uuid("controller"));
    }
    operations.push(json!({
        "op": "insert",
        "table": "Interface",
        "uuid-name": "local_iface",
        "row": {
            "name": name,
            "type": "internal",
            "external_ids": empty_map(),
            "other_config": empty_map(),
            "options": empty_map(),
        },
    }));
    operations.push(json!({
        "op": "insert",
        "table": "Port",
        "uuid-name": "local_port",
        "row": {
            "name": name,
            "interfaces": set_value(vec![named_uuid("local_iface")]),
            "external_ids": empty_map(),
            "other_config": empty_map(),
        },
    }));
    let mut bridge_row = Map::new();
    bridge_row.insert("name".into(), json!(name));
    bridge_row.insert("ports".into(), set_value(vec![named_uuid("local_port")]));
    bridge_row.insert("stp_enable".into(), json!(false));
    bridge_row.insert(
        "fail_mode".into(),
        json!(if controller.is_some() {
            "secure"
        } else {
            "standalone"
        }),
    );
    bridge_row.insert("external_ids".into(), empty_map());
    let other_config = match dpid {
        Some(dpid) => json!(["map", [["datapath-id", format!("{dpid:016x}")]]]),
        None => empty_map(),
    };
    bridge_row.insert("other_config".into(), other_config);
    if let Some(controller) = controller_ref {
        bridge_row.insert("controller".into(), set_value(vec![controller]));
    }
    operations.push(json!({
        "op": "insert",
        "table": "Bridge",
        "uuid-name": "bridge",
        "row": Value::Object(bridge_row),
    }));
    operations.push(json!({
        "op": "mutate",
        "table": "Open_vSwitch",
        "where": where_eq("_uuid", uuid_value(&ovs_uuid)),
        "mutations": [
            ["bridges", "insert", set_value(vec![named_uuid("bridge")])],
            ["next_cfg", "+=", 1],
        ],
    }));
    db.transact(operations)?;
    Ok(())
}

pub fn delete_bridge(name: &str) -> Result<()> {
    let mut db = OvsDb::connect()?;
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    let rows = select(
        &mut db,
        "Bridge",
        &["_uuid", "ports", "controller"],
        where_eq("name", json!(name)),
    )?;
    let Some(row) = rows.first() else {
        return Ok(());
    };
    let Some(bridge_uuid) = row.get("_uuid").and_then(parse_uuid) else {
        return Ok(());
    };
    let port_uuids: Vec<String> = row
        .get("ports")
        .map(|ports| parse_set(ports).iter().filter_map(parse_uuid).collect())
        .unwrap_or_default();
    let controller_uuids: Vec<String> = row
        .get("controller")
        .map(|controllers| {
            parse_set(controllers)
                .iter()
                .filter_map(parse_uuid)
                .collect()
        })
        .unwrap_or_default();
    let mut operations = vec![
        json!({
            "op": "mutate",
            "table": "Open_vSwitch",
            "where": where_eq("_uuid", uuid_value(&ovs_uuid)),
            "mutations": [
                ["bridges", "delete", set_value(vec![uuid_value(&bridge_uuid)])],
                ["next_cfg", "+=", 1],
            ],
        }),
        delete_by_uuid("Bridge", &bridge_uuid),
    ];
    for port_uuid in port_uuids {
        let port_rows = select(
            &mut db,
            "Port",
            &["interfaces"],
            where_eq("_uuid", uuid_value(&port_uuid)),
        )?;
        if let Some(port) = port_rows.first()
            && let Some(interfaces) = port.get("interfaces")
        {
            for interface in parse_set(interfaces) {
                if let Some(interface_uuid) = parse_uuid(&interface) {
                    operations.push(delete_by_uuid("Interface", &interface_uuid));
                }
            }
        }
        operations.push(delete_by_uuid("Port", &port_uuid));
    }
    for controller_uuid in controller_uuids {
        operations.push(delete_by_uuid("Controller", &controller_uuid));
    }
    db.transact(operations)?;
    Ok(())
}

pub fn list_ports(bridge: &str) -> Result<Vec<String>> {
    let mut db = OvsDb::connect()?;
    let rows = select(
        &mut db,
        "Bridge",
        &["ports"],
        where_eq("name", json!(bridge)),
    )?;
    let Some(row) = rows.first() else {
        return Err(Error::Config(format!("OVS bridge '{bridge}' not found")));
    };
    let port_uuids: Vec<String> = row
        .get("ports")
        .map(|ports| parse_set(ports).iter().filter_map(parse_uuid).collect())
        .unwrap_or_default();
    let port_rows = select(&mut db, "Port", &["_uuid", "name"], json!([]))?;
    let names: HashMap<String, String> = port_rows
        .iter()
        .filter_map(|row| {
            let uuid = row.get("_uuid").and_then(parse_uuid)?;
            let name = row.get("name")?.as_str()?.to_string();
            Some((uuid, name))
        })
        .collect();
    Ok(port_uuids
        .iter()
        .filter_map(|uuid| names.get(uuid).cloned())
        .collect())
}

/// Prepare `ovs-ofctl <command...> <bridge> <args...>`.
///
/// `command` is the subcommand, optionally preceded by options.
pub fn ofctl(bridge: &str, command: &[&str], args: &[&str]) -> Result<Command> {
    // vswitchd creates bridges asynchronously; wait for its OpenFlow socket.
    let run_dir = std::env::var_os("OVS_RUNDIR")
        .map(PathBuf::from)
        .or_else(|| default_socket_path().parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let socket = run_dir.join(format!("{bridge}.mgmt"));
    let deadline = Instant::now() + OPENFLOW_SOCKET_TIMEOUT;
    while !socket.exists() {
        if Instant::now() >= deadline {
            return Err(Error::Command(format!(
                "OpenFlow socket {} not found (is ovs-vswitchd running?)",
                socket.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut process = Command::new("ovs-ofctl");
    process
        .env("OVS_RUNDIR", run_dir)
        // Terminals default to port names, which carry the lab prefix.
        .arg("--no-names")
        .args(command)
        .arg(bridge)
        .args(args);
    Ok(process)
}

/// Run a prepared `ovs-ofctl` command and return its standard output.
pub(crate) fn ofctl_output(mut process: Command) -> Result<String> {
    let output = process
        .stdin(Stdio::null())
        .output()
        .map_err(ofctl_spawn_error)?;
    if !output.status.success() {
        return Err(Error::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Explain a failure to start `ovs-ofctl`.
pub fn ofctl_spawn_error(error: std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        Error::Command("ovs-ofctl is not installed (it comes with Open vSwitch)".into())
    } else {
        error.into()
    }
}

pub fn add_port(bridge: &str, port_name: &str) -> Result<()> {
    add_port_with_number(bridge, port_name, None)
}

/// Add a port with a fixed OpenFlow port number instead of one chosen by OVS.
pub fn add_port_with_number(bridge: &str, port_name: &str, number: Option<u16>) -> Result<()> {
    let mut db = OvsDb::connect()?;
    let Some(bridge_uuid) = find_uuid_by_name(&mut db, "Bridge", bridge)? else {
        return Err(Error::Config(format!("OVS bridge '{bridge}' not found")));
    };
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    if find_uuid_by_name(&mut db, "Port", port_name)?.is_some() {
        return Err(Error::Config(format!(
            "OVS port '{port_name}' already exists"
        )));
    }
    let mut interface = json!({
        "name": port_name,
        "type": "",
        "external_ids": empty_map(),
        "other_config": empty_map(),
        "options": empty_map(),
    });
    if let Some(number) = number {
        interface["ofport_request"] = json!(number);
    }
    let operations = vec![
        json!({
            "op": "insert",
            "table": "Interface",
            "uuid-name": "port_iface",
            "row": interface,
        }),
        json!({
            "op": "insert",
            "table": "Port",
            "uuid-name": "port",
            "row": {
                "name": port_name,
                "interfaces": set_value(vec![named_uuid("port_iface")]),
                "external_ids": empty_map(),
                "other_config": empty_map(),
            },
        }),
        json!({
            "op": "mutate",
            "table": "Bridge",
            "where": where_eq("_uuid", uuid_value(&bridge_uuid)),
            "mutations": [["ports", "insert", set_value(vec![named_uuid("port")])]],
        }),
        bump_cfg_op(&ovs_uuid),
    ];
    db.transact(operations)?;
    Ok(())
}

pub fn remove_port(bridge: &str, port_name: &str) -> Result<()> {
    let mut db = OvsDb::connect()?;
    let Some(bridge_uuid) = find_uuid_by_name(&mut db, "Bridge", bridge)? else {
        return Err(Error::Config(format!("OVS bridge '{bridge}' not found")));
    };
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    let bridge_rows = select(
        &mut db,
        "Bridge",
        &["ports"],
        where_eq("_uuid", uuid_value(&bridge_uuid)),
    )?;
    let port_uuids: Vec<String> = bridge_rows
        .first()
        .and_then(|row| row.get("ports"))
        .map(|ports| parse_set(ports).iter().filter_map(parse_uuid).collect())
        .unwrap_or_default();
    let Some(port_uuid) = find_uuid_by_name(&mut db, "Port", port_name)? else {
        return Err(Error::Config(format!("OVS port '{port_name}' not found")));
    };
    if !port_uuids.contains(&port_uuid) {
        return Err(Error::Config(format!(
            "OVS port '{port_name}' is not attached to bridge '{bridge}'"
        )));
    }
    let port_rows = select(
        &mut db,
        "Port",
        &["interfaces"],
        where_eq("_uuid", uuid_value(&port_uuid)),
    )?;
    let mut operations = vec![
        json!({
            "op": "mutate",
            "table": "Bridge",
            "where": where_eq("_uuid", uuid_value(&bridge_uuid)),
            "mutations": [["ports", "delete", set_value(vec![uuid_value(&port_uuid)])]],
        }),
        bump_cfg_op(&ovs_uuid),
        delete_by_uuid("Port", &port_uuid),
    ];
    if let Some(port) = port_rows.first()
        && let Some(interfaces) = port.get("interfaces")
    {
        for interface in parse_set(interfaces) {
            if let Some(interface_uuid) = parse_uuid(&interface) {
                operations.push(delete_by_uuid("Interface", &interface_uuid));
            }
        }
    }
    db.transact(operations)?;
    Ok(())
}

/// Configure the OVS access VLAN tag and trunk VLAN set on a port.
///
/// Pass `tag = None` and an empty `trunks` slice to clear VLAN settings.
pub fn set_port_vlan(port: &str, tag: Option<u16>, trunks: &[u16]) -> Result<()> {
    let row = port_vlan_row(tag, trunks)?;
    let mut db = OvsDb::connect()?;
    let Some(port_uuid) = find_uuid_by_name(&mut db, "Port", port)? else {
        return Err(Error::Config(format!("OVS port '{port}' not found")));
    };
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    db.transact(vec![
        json!({
            "op": "update",
            "table": "Port",
            "where": where_eq("_uuid", uuid_value(&port_uuid)),
            "row": row,
        }),
        bump_cfg_op(&ovs_uuid),
    ])?;
    Ok(())
}

/// Set only the access VLAN tag of an OVS port, preserving trunk settings is
/// not required here because callers normally configure both together via
/// [`set_port_vlan`].
pub fn set_port_tag(port: &str, tag: Option<u16>) -> Result<()> {
    if let Some(tag) = tag
        && tag > 4095
    {
        return Err(Error::Config(format!(
            "OVS VLAN tag {tag} is outside 0-4095"
        )));
    }
    let mut db = OvsDb::connect()?;
    let Some(port_uuid) = find_uuid_by_name(&mut db, "Port", port)? else {
        return Err(Error::Config(format!("OVS port '{port}' not found")));
    };
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    let value = match tag {
        Some(tag) => json!(tag),
        None => set_value(Vec::new()),
    };
    db.transact(vec![
        json!({
            "op": "update",
            "table": "Port",
            "where": where_eq("_uuid", uuid_value(&port_uuid)),
            "row": {"tag": value},
        }),
        bump_cfg_op(&ovs_uuid),
    ])?;
    Ok(())
}

/// Set only the allowed trunk VLANs of an OVS port.
pub fn set_port_trunks(port: &str, trunks: &[u16]) -> Result<()> {
    if let Some(invalid) = trunks.iter().find(|vlan| **vlan > 4095) {
        return Err(Error::Config(format!(
            "OVS trunk VLAN {invalid} is outside 0-4095"
        )));
    }
    let mut db = OvsDb::connect()?;
    let Some(port_uuid) = find_uuid_by_name(&mut db, "Port", port)? else {
        return Err(Error::Config(format!("OVS port '{port}' not found")));
    };
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    db.transact(vec![
        json!({
            "op": "update",
            "table": "Port",
            "where": where_eq("_uuid", uuid_value(&port_uuid)),
            "row": {"trunks": set_value(trunks.iter().map(|vlan| json!(vlan)).collect())},
        }),
        bump_cfg_op(&ovs_uuid),
    ])?;
    Ok(())
}

fn update_bridge(bridge: &str, row: Value) -> Result<()> {
    let mut db = OvsDb::connect()?;
    let Some(bridge_uuid) = find_uuid_by_name(&mut db, "Bridge", bridge)? else {
        return Err(Error::Config(format!("OVS bridge '{bridge}' not found")));
    };
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    let operation = json!({
        "op": "update",
        "table": "Bridge",
        "where": where_eq("_uuid", uuid_value(&bridge_uuid)),
        "row": row,
    });
    db.transact(vec![operation, bump_cfg_op(&ovs_uuid)])?;
    Ok(())
}

pub fn set_controller(bridge: &str, target: Option<&str>) -> Result<()> {
    let mut db = OvsDb::connect()?;
    let Some(bridge_uuid) = find_uuid_by_name(&mut db, "Bridge", bridge)? else {
        return Err(Error::Config(format!("OVS bridge '{bridge}' not found")));
    };
    let ovs_uuid = open_vswitch_uuid(&mut db)?;
    let bridge_rows = select(
        &mut db,
        "Bridge",
        &["controller"],
        where_eq("_uuid", uuid_value(&bridge_uuid)),
    )?;
    let controller_uuids: Vec<String> = bridge_rows
        .first()
        .and_then(|row| row.get("controller"))
        .map(|controllers| {
            parse_set(controllers)
                .iter()
                .filter_map(parse_uuid)
                .collect()
        })
        .unwrap_or_default();
    let mut operations = Vec::new();
    if !controller_uuids.is_empty() {
        let values: Vec<Value> = controller_uuids
            .iter()
            .map(|uuid| uuid_value(uuid))
            .collect();
        operations.push(json!({
            "op": "mutate",
            "table": "Bridge",
            "where": where_eq("_uuid", uuid_value(&bridge_uuid)),
            "mutations": [["controller", "delete", set_value(values)]],
        }));
        for controller_uuid in &controller_uuids {
            operations.push(delete_by_uuid("Controller", controller_uuid));
        }
    }
    if let Some(target) = target {
        operations.push(json!({
            "op": "insert",
            "table": "Controller",
            "uuid-name": "controller",
            "row": {"target": target},
        }));
        operations.push(json!({
            "op": "mutate",
            "table": "Bridge",
            "where": where_eq("_uuid", uuid_value(&bridge_uuid)),
            "mutations": [["controller", "insert", set_value(vec![named_uuid("controller")])]],
        }));
    }
    operations.push(json!({
        "op": "update",
        "table": "Bridge",
        "where": where_eq("_uuid", uuid_value(&bridge_uuid)),
        "row": {"fail_mode": if target.is_some() { "secure" } else { "standalone" }},
    }));
    operations.push(bump_cfg_op(&ovs_uuid));
    db.transact(operations)?;
    Ok(())
}

/// Names of the bridges that are connected to at least one controller.
pub fn connected_bridges() -> Result<HashSet<String>> {
    let mut db = OvsDb::connect()?;
    let connected: HashSet<String> = select(
        &mut db,
        "Controller",
        &["_uuid"],
        where_eq("is_connected", json!(true)),
    )?
    .iter()
    .filter_map(|row| row.get("_uuid").and_then(parse_uuid))
    .collect();
    let bridges = select(&mut db, "Bridge", &["name", "controller"], json!([]))?;
    Ok(bridges
        .iter()
        .filter(|row| {
            row.get("controller").is_some_and(|controllers| {
                parse_set(controllers)
                    .iter()
                    .filter_map(parse_uuid)
                    .any(|uuid| connected.contains(&uuid))
            })
        })
        .filter_map(|row| row.get("name")?.as_str().map(str::to_string))
        .collect())
}

pub fn set_fail_mode(bridge: &str, mode: &str) -> Result<()> {
    if !matches!(mode, "standalone" | "secure") {
        return Err(Error::Config(format!(
            "invalid OVS fail mode '{mode}' (use standalone or secure)"
        )));
    }
    update_bridge(bridge, json!({"fail_mode": mode}))
}

pub fn set_stp(bridge: &str, enabled: bool) -> Result<()> {
    update_bridge(bridge, json!({"stp_enable": enabled}))
}

pub fn set_datapath_type(bridge: &str, datapath_type: &str) -> Result<()> {
    update_bridge(bridge, json!({"datapath_type": datapath_type}))
}

#[derive(Clone, Debug)]
pub struct OvsPortInfo {
    pub name: String,
    pub tag: Option<u16>,
    pub trunks: Vec<u16>,
}

#[derive(Clone, Debug)]
pub struct OvsBridgeInfo {
    pub name: String,
    pub ports: Vec<String>,
    pub port_details: Vec<OvsPortInfo>,
    pub controller: Option<String>,
    /// OpenFlow datapath ID as 16 hexadecimal digits.
    pub datapath_id: Option<String>,
    pub fail_mode: Option<String>,
    pub stp: bool,
    pub protocols: Vec<String>,
    pub datapath_type: Option<String>,
}

pub fn show() -> Result<Vec<OvsBridgeInfo>> {
    let mut db = OvsDb::connect()?;
    let bridge_rows = select(
        &mut db,
        "Bridge",
        &[
            "_uuid",
            "name",
            "ports",
            "controller",
            "fail_mode",
            "stp_enable",
            "protocols",
            "datapath_type",
            "datapath_id",
        ],
        json!([]),
    )?;
    let port_rows = select(
        &mut db,
        "Port",
        &["_uuid", "name", "tag", "trunks"],
        json!([]),
    )?;
    let port_info: HashMap<String, OvsPortInfo> = port_rows
        .iter()
        .filter_map(|row| {
            let uuid = row.get("_uuid").and_then(parse_uuid)?;
            let name = row.get("name")?.as_str()?.to_string();
            let tag = row.get("tag").and_then(parse_optional_u16);
            let trunks = row.get("trunks").map(parse_u16_set).unwrap_or_default();
            Some((uuid, OvsPortInfo { name, tag, trunks }))
        })
        .collect();
    let controller_rows = select(&mut db, "Controller", &["_uuid", "target"], json!([]))?;
    let controller_targets: HashMap<String, String> = controller_rows
        .iter()
        .filter_map(|row| {
            let uuid = row.get("_uuid").and_then(parse_uuid)?;
            let target = row.get("target")?.as_str()?.to_string();
            Some((uuid, target))
        })
        .collect();
    let mut bridges: Vec<OvsBridgeInfo> = bridge_rows
        .iter()
        .filter_map(|row| {
            let name = row.get("name")?.as_str()?.to_string();
            let port_details: Vec<OvsPortInfo> = row
                .get("ports")
                .map(|ports| {
                    parse_set(ports)
                        .iter()
                        .filter_map(parse_uuid)
                        .filter_map(|uuid| port_info.get(&uuid).cloned())
                        .collect()
                })
                .unwrap_or_default();
            let ports = port_details.iter().map(|port| port.name.clone()).collect();
            let controller = row.get("controller").and_then(|controllers| {
                parse_set(controllers)
                    .iter()
                    .filter_map(parse_uuid)
                    .find_map(|uuid| controller_targets.get(&uuid).cloned())
            });
            Some(OvsBridgeInfo {
                name,
                ports,
                port_details,
                controller,
                datapath_id: row.get("datapath_id").and_then(parse_optional_string),
                fail_mode: row.get("fail_mode").and_then(parse_optional_string),
                stp: row
                    .get("stp_enable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                protocols: row
                    .get("protocols")
                    .map(parse_string_list)
                    .unwrap_or_default(),
                datapath_type: row.get("datapath_type").and_then(parse_optional_string),
            })
        })
        .collect();
    bridges.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(bridges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ovsdb_sets_and_uuids() {
        let value = json!(["set", [["uuid", "abc"], ["uuid", "def"]]]);
        let uuids: Vec<String> = parse_set(&value).iter().filter_map(parse_uuid).collect();
        assert_eq!(uuids, vec!["abc", "def"]);
        assert_eq!(
            parse_set(&json!(["uuid", "abc"])),
            vec![json!(["uuid", "abc"])]
        );
        assert_eq!(parse_u16_set(&json!(10)), vec![10]);
        assert_eq!(parse_string_list(&json!("OpenFlow13")), vec!["OpenFlow13"]);
        assert!(parse_set(&json!(["set", []])).is_empty());
        assert_eq!(
            parse_optional_string(&json!("standalone")),
            Some("standalone".into())
        );
        assert_eq!(parse_optional_string(&json!(["set", []])), None);
        assert_eq!(
            parse_string_list(&json!(["set", ["OpenFlow13", "OpenFlow14"]])),
            vec!["OpenFlow13", "OpenFlow14"]
        );
    }

    #[test]
    fn parses_optional_vlan_values() {
        assert_eq!(parse_optional_u16(&json!(42)), Some(42));
        assert_eq!(parse_optional_u16(&json!(["set", []])), None);
        assert_eq!(parse_u16_set(&json!(["set", [10, 20]])), vec![10, 20]);
        let row = port_vlan_row(Some(10), &[10, 20]).unwrap();
        assert_eq!(row["tag"], json!(10));
        assert_eq!(row["trunks"], json!(["set", [10, 20]]));
        assert!(port_vlan_row(Some(5000), &[]).is_err());
    }

    #[test]
    fn encodes_where_clause() {
        let clause = where_eq("name", json!("s1"));
        assert_eq!(clause, json!([["name", "==", "s1"]]));
        assert_eq!(uuid_value("u"), json!(["uuid", "u"]));
    }
}
