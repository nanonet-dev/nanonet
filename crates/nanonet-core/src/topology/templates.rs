//! Mininet-style topology templates.
//!
//! Templates are parsed from the same compact syntax used by Mininet's
//! `--topo` option: `single,4`, `reversed,3`, `linear,3,2`, `tree,2,2` and
//! `torus,2,3`.

use std::collections::HashSet;

use crate::config::{LinkParams, SwitchType};
use crate::error::{Error, Result};

use super::Topology;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopoSpec {
    Single(usize),
    Reversed(usize),
    Linear {
        switches: usize,
        hosts_per_switch: usize,
    },
    Tree {
        depth: usize,
        fanout: usize,
    },
    Torus {
        rows: usize,
        cols: usize,
    },
}

impl TopoSpec {
    pub fn parse(spec: &str) -> Result<Self> {
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        let Some((kind, args)) = parts.split_first() else {
            return Err(Error::Topology("empty topology specification".into()));
        };
        let parse_usize = |value: &str, name: &str| -> Result<usize> {
            let parsed: usize = value.parse().map_err(|_| {
                Error::Topology(format!("topology '{kind}' has invalid {name} '{value}'"))
            })?;
            if parsed == 0 || parsed > 10_000 {
                return Err(Error::Topology(format!(
                    "topology '{kind}' {name} must be between 1 and 10000"
                )));
            }
            Ok(parsed)
        };
        match kind.to_ascii_lowercase().as_str() {
            "single" | "reversed" => {
                if args.is_empty() || args.len() > 1 {
                    return Err(Error::Topology(format!("usage: {kind},<hosts>")));
                }
                let count = parse_usize(args[0], "host count")?;
                if kind.eq_ignore_ascii_case("single") {
                    Ok(Self::Single(count))
                } else {
                    Ok(Self::Reversed(count))
                }
            }
            "linear" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(Error::Topology(
                        "usage: linear,<switches>[,<hosts per switch>]".into(),
                    ));
                }
                let switches = parse_usize(args[0], "switch count")?;
                let hosts_per_switch = if args.len() == 2 {
                    parse_usize(args[1], "host count")?
                } else {
                    1
                };
                if switches.saturating_mul(hosts_per_switch) > 10_000 {
                    return Err(Error::Topology(
                        "linear topology would create more than 10000 hosts".into(),
                    ));
                }
                Ok(Self::Linear {
                    switches,
                    hosts_per_switch,
                })
            }
            "tree" => {
                if args.len() != 2 {
                    return Err(Error::Topology("usage: tree,<depth>,<fanout>".into()));
                }
                let depth = parse_usize(args[0], "depth")?;
                let fanout = parse_usize(args[1], "fanout")?;
                if depth > 16 || fanout > 1024 {
                    return Err(Error::Topology(
                        "tree topology depth/fanout is too large".into(),
                    ));
                }
                Ok(Self::Tree { depth, fanout })
            }
            "torus" => {
                if args.len() != 2 {
                    return Err(Error::Topology("usage: torus,<rows>,<cols>".into()));
                }
                let rows = parse_usize(args[0], "row count")?;
                let cols = parse_usize(args[1], "column count")?;
                if rows.saturating_mul(cols) > 10_000 {
                    return Err(Error::Topology(
                        "torus topology would create more than 10000 switches".into(),
                    ));
                }
                Ok(Self::Torus { rows, cols })
            }
            other => Err(Error::Topology(format!(
                "unknown topology '{other}' (use single, reversed, linear, tree or torus)"
            ))),
        }
    }

    pub fn build(
        &self,
        switch_type: SwitchType,
        link_params: Option<&LinkParams>,
    ) -> Result<Topology> {
        let mut builder = TemplateBuilder::new(switch_type, link_params.cloned());
        match self {
            Self::Single(count) => builder.single(*count, false),
            Self::Reversed(count) => builder.single(*count, true),
            Self::Linear {
                switches,
                hosts_per_switch,
            } => builder.linear(*switches, *hosts_per_switch),
            Self::Tree { depth, fanout } => builder.tree(*depth, *fanout),
            Self::Torus { rows, cols } => builder.torus(*rows, *cols),
        }
    }
}

impl Topology {
    /// Build a topology from a Mininet-style specification string.
    pub fn from_template(spec: &str, switch_type: SwitchType) -> Result<Self> {
        TopoSpec::parse(spec)?.build(switch_type, None)
    }
}

struct TemplateBuilder {
    topology: Topology,
    switch_type: SwitchType,
    link_params: Option<LinkParams>,
}

impl TemplateBuilder {
    fn new(switch_type: SwitchType, link_params: Option<LinkParams>) -> Self {
        Self {
            topology: Topology::new(),
            switch_type,
            link_params,
        }
    }

    fn add_switch(&mut self, name: &str) {
        self.topology = self
            .topology
            .clone()
            .add_switch(name, self.switch_type.clone());
    }

    fn add_host(&mut self, name: &str) {
        self.topology = self.topology.clone().add_host_auto(name, 8);
    }

    fn connect(&mut self, a: &str, b: &str) {
        let topology = self.topology.clone();
        self.topology = match &self.link_params {
            Some(params) => topology.connect_with_params(a, b, params.clone()),
            None => topology.connect(a, b),
        };
    }

    fn single(&mut self, count: usize, reversed: bool) -> Result<Topology> {
        self.add_switch("s1");
        let mut hosts = Vec::with_capacity(count);
        for index in 1..=count {
            let name = format!("h{index}");
            self.add_host(&name);
            hosts.push(name);
        }
        if reversed {
            hosts.reverse();
        }
        for host in hosts {
            self.connect(&host, "s1");
        }
        Ok(self.topology.clone())
    }

    fn linear(&mut self, switches: usize, hosts_per_switch: usize) -> Result<Topology> {
        for index in 1..=switches {
            self.add_switch(&format!("s{index}"));
        }
        for index in 2..=switches {
            self.connect(&format!("s{}", index - 1), &format!("s{index}"));
        }
        let mut host_id = 0usize;
        for switch in 1..=switches {
            for _ in 0..hosts_per_switch {
                host_id += 1;
                let host = format!("h{host_id}");
                self.add_host(&host);
                self.connect(&host, &format!("s{switch}"));
            }
        }
        Ok(self.topology.clone())
    }

    fn tree(&mut self, depth: usize, fanout: usize) -> Result<Topology> {
        self.add_switch("s1");
        let mut switch_count = 1usize;
        let mut host_count = 0usize;
        self.tree_children(1, 1, depth, fanout, &mut switch_count, &mut host_count)?;
        Ok(self.topology.clone())
    }

    #[allow(clippy::too_many_arguments)]
    fn tree_children(
        &mut self,
        switch_id: usize,
        level: usize,
        depth: usize,
        fanout: usize,
        switch_count: &mut usize,
        host_count: &mut usize,
    ) -> Result<()> {
        if level >= depth {
            for _ in 0..fanout {
                *host_count += 1;
                let host = format!("h{}", *host_count);
                self.add_host(&host);
                self.connect(&host, &format!("s{switch_id}"));
            }
            return Ok(());
        }
        for _ in 0..fanout {
            *switch_count += 1;
            let child = *switch_count;
            let child_name = format!("s{child}");
            self.add_switch(&child_name);
            self.connect(&format!("s{switch_id}"), &child_name);
            self.tree_children(child, level + 1, depth, fanout, switch_count, host_count)?;
        }
        Ok(())
    }

    fn torus(&mut self, rows: usize, cols: usize) -> Result<Topology> {
        let switch_name = |row: usize, col: usize| format!("s{}_{}", row, col);
        let mut host_id = 0usize;
        for row in 0..rows {
            for col in 0..cols {
                let name = switch_name(row, col);
                self.add_switch(&name);
                host_id += 1;
                let host = format!("h{host_id}");
                self.add_host(&host);
                self.connect(&host, &name);
            }
        }
        let mut edges = HashSet::new();
        let mut connect_once = |this: &mut Self, a: &str, b: &str| {
            let key = if a <= b {
                (a.to_string(), b.to_string())
            } else {
                (b.to_string(), a.to_string())
            };
            if edges.insert(key) {
                this.connect(a, b);
            }
        };
        for row in 0..rows {
            for col in 0..cols {
                let current = switch_name(row, col);
                if cols > 1 {
                    let right = switch_name(row, (col + 1) % cols);
                    connect_once(self, &current, &right);
                }
                if rows > 1 {
                    let down = switch_name((row + 1) % rows, col);
                    connect_once(self, &current, &down);
                }
            }
        }
        Ok(self.topology.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SwitchType;

    fn build(spec: &str) -> Topology {
        TopoSpec::parse(spec)
            .unwrap()
            .build(SwitchType::LinuxBridge, None)
            .unwrap()
            .build()
            .unwrap()
    }

    #[test]
    fn parses_and_builds_single_and_reversed() {
        let single = build("single,4");
        assert_eq!(single.hosts().len(), 4);
        assert_eq!(single.switches().len(), 1);
        assert_eq!(single.links().len(), 4);

        let reversed = build("reversed,3");
        assert_eq!(reversed.hosts().len(), 3);
        assert_eq!(reversed.links()[0].node_a(), "h3");
    }

    #[test]
    fn builds_linear_tree_and_torus() {
        let linear = build("linear,3,2");
        assert_eq!(linear.switches().len(), 3);
        assert_eq!(linear.hosts().len(), 6);
        assert_eq!(linear.links().len(), 8);

        let tree = build("tree,2,2");
        assert_eq!(tree.switches().len(), 3);
        assert_eq!(tree.hosts().len(), 4);
        assert_eq!(tree.links().len(), 6);

        let torus = build("torus,2,2");
        assert_eq!(torus.switches().len(), 4);
        assert_eq!(torus.hosts().len(), 4);
        // Each switch has one host and each grid neighbour edge is added once.
        assert_eq!(torus.links().len(), 8);
    }

    #[test]
    fn rejects_bad_specs() {
        for spec in ["", "single,0", "linear", "tree,2", "wat,2"] {
            assert!(TopoSpec::parse(spec).is_err(), "{spec} should fail");
        }
    }
}
