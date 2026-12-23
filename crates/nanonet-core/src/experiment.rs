//! Declarative experiment scenarios and assertions.
//!
//! A scenario is a timed list of topology mutations (link down/up, reshaping,
//! commands, captures) followed by structured checks. It can be run through
//! the Rust API or `nanonet run`.

use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::config::LinkParams;
use crate::error::{Error, Result};
use crate::runtime::Runtime;
use crate::topology::{parse_duration, parse_link_params_directional};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    #[serde(default)]
    pub name: Option<String>,
    /// Optional total run time. Defaults to the latest step timestamp.
    #[serde(default)]
    pub duration: Option<String>,
    #[serde(default)]
    pub steps: Vec<ScenarioStep>,
    #[serde(default)]
    pub checks: Vec<ScenarioCheck>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioStep {
    /// Offset from scenario start, e.g. `500ms`, `2s`.
    pub at: String,
    pub action: ScenarioAction,
    #[serde(default)]
    pub a: Option<String>,
    #[serde(default)]
    pub b: Option<String>,
    /// Link parameter specification for `link_params`.
    #[serde(default)]
    pub params: Option<String>,
    /// Host name for `exec` or `capture`.
    #[serde(default)]
    pub host: Option<String>,
    /// Command for `exec`.
    #[serde(default)]
    pub command: Option<String>,
    /// Interface inside `host` for `capture`.
    #[serde(default)]
    pub interface: Option<String>,
    /// Output pcap path for `capture`.
    #[serde(default)]
    pub output: Option<String>,
    /// Open vSwitch switch for `add_flow` or `del_flows`.
    #[serde(default)]
    pub switch: Option<String>,
    /// Flow for `add_flow`, in `ovs-ofctl` syntax.
    #[serde(default)]
    pub flow: Option<String>,
    /// Which flows `del_flows` deletes; all of them if absent.
    #[serde(default, rename = "match")]
    pub matching: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenarioAction {
    LinkDown,
    LinkUp,
    LinkParams,
    LinkClear,
    Exec,
    Capture,
    AddFlow,
    DelFlows,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScenarioCheck {
    Ping {
        source: String,
        target: String,
        #[serde(default = "default_timeout")]
        timeout: u32,
    },
    LatencyMaxMs {
        source: String,
        target: String,
        max: f64,
        #[serde(default = "default_samples")]
        samples: u32,
    },
    LossMaxPercent {
        source: String,
        target: String,
        max: f64,
        #[serde(default = "default_samples")]
        samples: u32,
    },
    ThroughputMinMbps {
        source: String,
        target: String,
        min: f64,
        #[serde(default = "default_seconds")]
        seconds: u32,
    },
}

fn default_timeout() -> u32 {
    2
}
fn default_samples() -> u32 {
    4
}
fn default_seconds() -> u32 {
    2
}

#[derive(Clone, Debug)]
pub struct CheckResult {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Clone, Debug, Default)]
pub struct ScenarioReport {
    pub results: Vec<CheckResult>,
}

impl ScenarioReport {
    pub fn passed(&self) -> bool {
        self.results.iter().all(|result| result.passed)
    }
}

impl Scenario {
    pub fn from_yaml(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let contents = std::fs::read_to_string(path)?;
        Self::from_yaml_str(&contents).map_err(|error| match error {
            Error::Topology(message) => Error::Topology(format!("{}: {message}", path.display())),
            other => other,
        })
    }

    pub fn from_yaml_str(contents: &str) -> Result<Self> {
        let scenario: Scenario = serde_yaml_ng::from_str(contents)
            .map_err(|error| Error::Topology(format!("invalid scenario: {error}")))?;
        scenario.validate()?;
        Ok(scenario)
    }

    pub fn validate(&self) -> Result<()> {
        let mut previous = Duration::ZERO;
        for (index, step) in self.steps.iter().enumerate() {
            let at = parse_duration(&step.at)
                .map_err(|error| Error::Topology(format!("step {index}: {error}")))?;
            if at < previous {
                return Err(Error::Topology(format!(
                    "step {index}: timestamps must be non-decreasing"
                )));
            }
            previous = at;
            step.validate_fields()
                .map_err(|error| Error::Topology(format!("step {index}: {error}")))?;
            if let Some(params) = &step.params {
                parse_link_params_directional(params)
                    .map_err(|error| Error::Topology(format!("step {index}: {error}")))?;
            }
        }
        if let Some(duration) = &self.duration {
            let duration = parse_duration(duration)
                .map_err(|error| Error::Topology(format!("duration: {error}")))?;
            if duration < previous {
                return Err(Error::Topology(
                    "scenario duration is shorter than the last step".into(),
                ));
            }
        }
        for (index, check) in self.checks.iter().enumerate() {
            match check {
                ScenarioCheck::Ping { source, target, .. }
                | ScenarioCheck::LatencyMaxMs { source, target, .. }
                | ScenarioCheck::LossMaxPercent { source, target, .. }
                | ScenarioCheck::ThroughputMinMbps { source, target, .. } => {
                    if source == target {
                        return Err(Error::Topology(format!(
                            "check {index}: source and target must differ"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn total_duration(&self) -> Result<Duration> {
        if let Some(duration) = &self.duration {
            return parse_duration(duration);
        }
        let mut total = Duration::ZERO;
        for step in &self.steps {
            let at = parse_duration(&step.at)?;
            if at > total {
                total = at;
            }
        }
        Ok(total)
    }
}

impl ScenarioStep {
    /// Check that the step has the fields its action needs and no others:
    /// ignoring one could change what the step does.
    fn validate_fields(&self) -> std::result::Result<(), String> {
        let (required, optional): (&[&str], &[&str]) = match self.action {
            ScenarioAction::LinkDown | ScenarioAction::LinkUp | ScenarioAction::LinkClear => {
                (&["a", "b"], &[])
            }
            ScenarioAction::LinkParams => (&["a", "b", "params"], &[]),
            ScenarioAction::Exec => (&["host", "command"], &[]),
            ScenarioAction::Capture => (&["host", "interface", "output"], &[]),
            ScenarioAction::AddFlow => (&["switch", "flow"], &[]),
            ScenarioAction::DelFlows => (&["switch"], &["match"]),
        };
        for (name, value) in [
            ("a", &self.a),
            ("b", &self.b),
            ("params", &self.params),
            ("host", &self.host),
            ("command", &self.command),
            ("interface", &self.interface),
            ("output", &self.output),
            ("switch", &self.switch),
            ("flow", &self.flow),
            ("match", &self.matching),
        ] {
            if value.is_none() && required.contains(&name) {
                return Err(format!("requires {name}"));
            }
            if value.is_some() && !required.contains(&name) && !optional.contains(&name) {
                return Err(format!("'{name}' does not apply to this action"));
            }
        }
        Ok(())
    }
}

/// Execute a scenario against a deployed runtime and evaluate its checks.
///
/// `stop` is polled while waiting for scheduled steps; returning true aborts
/// the wait early.
pub fn run_scenario(
    runtime: &Runtime,
    scenario: &Scenario,
    stop: impl Fn() -> bool,
) -> Result<ScenarioReport> {
    scenario.validate()?;
    let started = Instant::now();
    let mut captures: Vec<Child> = Vec::new();
    let mut scheduled: Vec<(Duration, usize)> = Vec::new();
    for (index, step) in scenario.steps.iter().enumerate() {
        scheduled.push((parse_duration(&step.at)?, index));
    }
    scheduled.sort_by_key(|(at, _)| *at);

    for (at, index) in scheduled {
        wait_until(started, at, &stop);
        if stop() {
            break;
        }
        let step = &scenario.steps[index];
        match step.action {
            ScenarioAction::LinkDown => {
                let (a, b) = (
                    step.a.as_deref().unwrap_or_default(),
                    step.b.as_deref().unwrap_or_default(),
                );
                let count = runtime.set_link_state(a, b, false)?;
                tracing::info!("t={at:?} link {a}<->{b} down ({count} link(s))");
            }
            ScenarioAction::LinkUp => {
                let (a, b) = (
                    step.a.as_deref().unwrap_or_default(),
                    step.b.as_deref().unwrap_or_default(),
                );
                let count = runtime.set_link_state(a, b, true)?;
                tracing::info!("t={at:?} link {a}<->{b} up ({count} link(s))");
            }
            ScenarioAction::LinkClear => {
                let (a, b) = (
                    step.a.as_deref().unwrap_or_default(),
                    step.b.as_deref().unwrap_or_default(),
                );
                let count = runtime.set_link_params(a, b, &LinkParams::default())?;
                tracing::info!("t={at:?} link {a}<->{b} cleared ({count} link(s))");
            }
            ScenarioAction::LinkParams => {
                let (a, b) = (
                    step.a.as_deref().unwrap_or_default(),
                    step.b.as_deref().unwrap_or_default(),
                );
                let spec = step.params.as_deref().unwrap_or_default();
                let (forward, reverse) = parse_link_params_directional(spec)?;
                let count = match reverse {
                    Some(reverse) => {
                        runtime.set_link_params_directional(a, b, &forward, &reverse)?
                    }
                    None => runtime.set_link_params(a, b, &forward)?,
                };
                tracing::info!("t={at:?} link {a}<->{b} reshaped ({count} link(s))");
            }
            ScenarioAction::Exec => {
                let host_name = step.host.as_deref().unwrap_or_default();
                let command = step.command.as_deref().unwrap_or_default();
                let host = runtime
                    .host(host_name)
                    .ok_or_else(|| Error::Command(format!("unknown host '{host_name}'")))?;
                let status = host.run_shell(command)?;
                tracing::info!("t={at:?} exec {host_name}: {command} -> {status}");
            }
            ScenarioAction::Capture => {
                let host_name = step.host.as_deref().unwrap_or_default();
                let host = runtime
                    .host(host_name)
                    .ok_or_else(|| Error::Command(format!("unknown host '{host_name}'")))?;
                let interface = step.interface.as_deref().unwrap_or_default();
                let output = step.output.as_deref().unwrap_or_default();
                if let Some(parent) = Path::new(output).parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let child =
                    host.spawn_program("tcpdump", &["-U", "-i", interface, "-w", output])?;
                captures.push(child);
                tracing::info!("t={at:?} capture {host_name}:{interface} -> {output}");
            }
            ScenarioAction::AddFlow | ScenarioAction::DelFlows => {
                let name = step.switch.as_deref().unwrap_or_default();
                let switch = runtime
                    .switch(name)
                    .ok_or_else(|| Error::Command(format!("unknown switch '{name}'")))?;
                if step.action == ScenarioAction::AddFlow {
                    let flow = step.flow.as_deref().unwrap_or_default();
                    switch.add_flow(flow)?;
                    tracing::info!("t={at:?} add flow {name}: {flow}");
                } else {
                    let matching = step.matching.as_deref();
                    switch.del_flows(matching)?;
                    tracing::info!(
                        "t={at:?} delete flows {name}: {}",
                        matching.unwrap_or("all")
                    );
                }
            }
        }
    }

    let total = scenario.total_duration()?;
    wait_until(started, total, &stop);

    for child in &mut captures {
        let _ = child.kill();
        let _ = child.wait();
    }

    let mut report = ScenarioReport::default();
    for (index, check) in scenario.checks.iter().enumerate() {
        if stop() {
            break;
        }
        let result = evaluate_check(runtime, index, check);
        report.results.push(result);
    }
    Ok(report)
}

fn wait_until(started: Instant, deadline: Duration, stop: &impl Fn() -> bool) {
    loop {
        let now = started.elapsed();
        if now >= deadline || stop() {
            return;
        }
        let remaining = deadline - now;
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}

fn evaluate_check(runtime: &Runtime, index: usize, check: &ScenarioCheck) -> CheckResult {
    let name = format!("check {}", index + 1);
    match check {
        ScenarioCheck::Ping {
            source,
            target,
            timeout,
        } => match runtime.ping_pair(source, target, *timeout) {
            Ok(true) => CheckResult {
                name: format!("{name}: ping {source} -> {target}"),
                passed: true,
                detail: "reachable".into(),
            },
            Ok(false) => CheckResult {
                name: format!("{name}: ping {source} -> {target}"),
                passed: false,
                detail: "unreachable".into(),
            },
            Err(error) => CheckResult {
                name: format!("{name}: ping {source} -> {target}"),
                passed: false,
                detail: error.to_string(),
            },
        },
        ScenarioCheck::LatencyMaxMs {
            source,
            target,
            max,
            samples,
        } => match runtime.ping_stats(source, target, *samples, 2) {
            Ok(stats) => {
                let avg = stats.rtt_avg_ms;
                let passed = stats.success() && avg.is_some_and(|value| value <= *max);
                CheckResult {
                    name: format!("{name}: latency {source} -> {target} <= {max} ms"),
                    passed,
                    detail: format!(
                        "loss={:.1}% avg_rtt={}",
                        stats.loss_percent,
                        avg.map(|value| format!("{value:.2} ms"))
                            .unwrap_or_else(|| "n/a".into())
                    ),
                }
            }
            Err(error) => CheckResult {
                name: format!("{name}: latency {source} -> {target} <= {max} ms"),
                passed: false,
                detail: error.to_string(),
            },
        },
        ScenarioCheck::LossMaxPercent {
            source,
            target,
            max,
            samples,
        } => match runtime.ping_stats(source, target, *samples, 2) {
            Ok(stats) => CheckResult {
                name: format!("{name}: loss {source} -> {target} <= {max}%"),
                passed: stats.loss_percent <= *max,
                detail: format!("loss={:.1}%", stats.loss_percent),
            },
            Err(error) => CheckResult {
                name: format!("{name}: loss {source} -> {target} <= {max}%"),
                passed: false,
                detail: error.to_string(),
            },
        },
        ScenarioCheck::ThroughputMinMbps {
            source,
            target,
            min,
            seconds,
        } => match runtime.iperf_pair(source, target, *seconds) {
            Ok(result) => {
                let mbps = result.mbps;
                CheckResult {
                    name: format!("{name}: throughput {source} -> {target} >= {min} Mbps"),
                    passed: mbps.is_some_and(|value| value >= *min),
                    detail: mbps
                        .map(|value| format!("{value:.2} Mbits/sec"))
                        .unwrap_or_else(|| "no throughput parsed".into()),
                }
            }
            Err(error) => CheckResult {
                name: format!("{name}: throughput {source} -> {target} >= {min} Mbps"),
                passed: false,
                detail: error.to_string(),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENARIO: &str = r#"
name: impairment-demo
duration: 3s
steps:
  - at: 500ms
    action: link_down
    a: h1
    b: s1
  - at: 1s
    action: link_up
    a: h1
    b: s1
  - at: 1500ms
    action: link_params
    a: h1
    b: s1
    params: delay=10ms,rev_delay=20ms
  - at: 2s
    action: exec
    host: h1
    command: ip -s link
checks:
  - type: ping
    source: h1
    target: h2
  - type: latency_max_ms
    source: h1
    target: h2
    max: 100
    samples: 3
  - type: loss_max_percent
    source: h1
    target: h2
    max: 5
  - type: throughput_min_mbps
    source: h1
    target: h2
    min: 5
    seconds: 2
"#;

    #[test]
    fn parses_and_validates_scenarios() {
        let scenario = Scenario::from_yaml_str(SCENARIO).unwrap();
        assert_eq!(scenario.name.as_deref(), Some("impairment-demo"));
        assert_eq!(scenario.steps.len(), 4);
        assert_eq!(scenario.checks.len(), 4);
        assert_eq!(scenario.total_duration().unwrap(), Duration::from_secs(3));
    }

    #[test]
    fn rejects_out_of_order_steps() {
        let yaml = r#"
steps:
  - at: 2s
    action: link_down
    a: h1
    b: s1
  - at: 1s
    action: link_up
    a: h1
    b: s1
"#;
        let error = Scenario::from_yaml_str(yaml).unwrap_err().to_string();
        assert!(error.contains("non-decreasing"), "{error}");
    }

    #[test]
    fn parses_and_validates_flow_steps() {
        let step = |fields: &str| {
            Scenario::from_yaml_str(&format!("steps:\n  - {{at: 0ms, {fields}}}\n"))
                .map(|scenario| scenario.steps[0].clone())
                .map_err(|error| error.to_string())
        };
        let add = step("action: add_flow, switch: s1, flow: 'in_port=1,actions=drop'").unwrap();
        assert_eq!(add.flow.as_deref(), Some("in_port=1,actions=drop"));
        let delete = step("action: del_flows, switch: s1, match: in_port=1").unwrap();
        assert_eq!(delete.matching.as_deref(), Some("in_port=1"));
        assert!(step("action: del_flows, switch: s1").is_ok());

        for (fields, expected) in [
            ("action: add_flow, flow: actions=drop", "requires switch"),
            ("action: add_flow, switch: s1", "requires flow"),
            ("action: del_flows", "requires switch"),
            (
                "action: del_flows, switch: s1, flow: in_port=1",
                "'flow' does not apply",
            ),
        ] {
            let error = step(fields).unwrap_err();
            assert!(error.contains(expected), "{fields}: {error}");
        }
    }

    #[test]
    fn rejects_unknown_and_misplaced_fields() {
        for (yaml, expected) in [
            ("duraton: 1s", "`duraton`"),
            (
                "steps: [{at: 0ms, action: exec, host: h1, comand: ls}]",
                "`comand`",
            ),
            (
                "steps: [{at: 0ms, action: link_down, a: h1, b: s1, params: loss=1}]",
                "'params' does not apply",
            ),
            ("steps: [{at: 0ms, action: link_down, a: h1}]", "requires b"),
            (
                "checks: [{type: ping, source: h1, target: h2, timout: 5}]",
                "`timout`",
            ),
            (
                "checks: [{type: ping, source: h1, target: h2, max: 5}]",
                "`max`",
            ),
        ] {
            let error = Scenario::from_yaml_str(yaml).unwrap_err().to_string();
            assert!(error.contains(expected), "{yaml}: {error}");
        }
    }

    #[test]
    fn rejects_unknown_action() {
        let yaml = r#"
steps:
  - at: 1s
    action: explode
"#;
        assert!(Scenario::from_yaml_str(yaml).is_err());
    }
}
