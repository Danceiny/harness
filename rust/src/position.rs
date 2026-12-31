//! What an engineer works as, and what that changes: which basics are asked earlier, whose reader a
//! report is written for, how high they can own a root cause.
//!
//! A position moves only the layer a basic is asked from. What the change itself asks for (a schema,
//! a contract, money, an incident) is asked of everybody.
use crate::bail;
use crate::config;
use crate::paths;
use crate::tasks::layer_code;
use crate::util::{self, Result};

pub struct Position {
    pub id: &'static str,
    pub who: &'static str,
    /// The highest layer they own, unless `[engineer.grade]` says another.
    pub owns: &'static str,
    /// Who a report is written for when nobody says.
    pub reader: &'static str,
    /// Basics asked from another layer than the usual one; empty is "not by layer".
    pub from: &'static [(&'static str, &'static str)],
}

pub const POSITIONS: [Position; 7] = [
    Position {
        id: "founder",
        who: "a founding engineer in a team of five or fewer",
        owns: "module",
        reader: "business",
        // There is no other team to agree with, and no second pair of eyes but another session.
        from: &[
            ("observed", "module"),
            ("reviewed", ""),
            ("agreed", ""),
            ("rollout", "cross_org"),
        ],
    },
    Position {
        id: "ic",
        who: "an engineer in a large organization",
        owns: "",
        reader: "lead",
        from: &[],
    },
    Position {
        id: "owner",
        who: "the owner of a direction",
        owns: "system",
        reader: "lead",
        from: &[("decided", "module"), ("observed", "module")],
    },
    Position {
        id: "lead",
        who: "a team lead",
        owns: "cross_org",
        reader: "business",
        from: &[("decided", "module"), ("agreed", "system")],
    },
    Position {
        id: "field",
        who: "an engineer who delivers at the customer's",
        owns: "module",
        reader: "business",
        from: &[("accepted", "module")],
    },
    Position {
        id: "cio",
        who: "whoever answers for an organization's technology",
        owns: "company",
        reader: "business",
        from: &[("decided", "module"), ("worth", "system")],
    },
    Position {
        id: "device",
        who: "an engineer or lead whose software runs on devices",
        owns: "module",
        reader: "quality",
        from: &[
            ("versions", "module"),
            ("rollout", "module"),
            ("observed", "module"),
        ],
    },
];

pub fn named(id: &str) -> Result<Option<&'static Position>> {
    let id = id.trim().to_lowercase();
    if id.is_empty() || id == "none" {
        return Ok(None);
    }
    match POSITIONS.iter().find(|known| known.id == id) {
        Some(known) => Ok(Some(known)),
        None => bail!(
            "unknown position {:?} (one of: {}, or none)",
            id,
            POSITIONS.map(|known| known.id).join(", ")
        ),
    }
}

/// What this engineer works as. A name nobody knows changes nothing: `harness doctor` is not the place
/// to stop work over it.
pub fn current() -> Option<&'static Position> {
    named(&config::load_engineer().ok()?.engineer.works_as)
        .ok()
        .flatten()
}

/// The highest layer this engineer owns, or empty when nobody said.
pub fn owns() -> String {
    let stated = config::load_engineer()
        .map(|engineer| engineer.engineer.grade.layer)
        .unwrap_or_default();
    match crate::tasks::normalize_layer(&stated) {
        Ok(layer) if !layer.is_empty() => layer,
        _ => current()
            .map(|known| known.owns.to_string())
            .unwrap_or_default(),
    }
}

/// The layer a basic is asked from in this position, `usual` when it says nothing.
pub fn asked_from(position: Option<&Position>, id: &str, usual: &'static str) -> &'static str {
    position
        .and_then(|known| known.from.iter().find(|(basic, _)| *basic == id))
        .map_or(usual, |(_, from)| from)
}

/// One line per position, for whoever chooses.
pub fn listed() -> Vec<String> {
    let now = current().map_or("", |known| known.id);
    POSITIONS
        .iter()
        .map(|known| {
            let moved: Vec<String> = known
                .from
                .iter()
                .map(|(id, from)| match *from {
                    "" => format!("{id} only when the change calls for it"),
                    from => format!("{id} from {}", layer_code(from)),
                })
                .collect();
            format!(
                "{} {:<8} {}: reports for {}{}{}",
                if known.id == now { "*" } else { " " },
                known.id,
                known.who,
                known.reader,
                if known.owns.is_empty() {
                    String::new()
                } else {
                    format!("; owns up to {}", layer_code(known.owns))
                },
                if moved.is_empty() {
                    String::new()
                } else {
                    format!("; asks {}", moved.join(", "))
                },
            )
        })
        .collect()
}

/// Write `works_as` into engineer.toml, leaving every other line as it is.
pub fn choose(id: &str) -> Result<Option<&'static Position>> {
    let chosen = named(id)?;
    let path = paths::engineer_config_in(&paths::home());
    let text = std::fs::read_to_string(&path).map_err(|error| {
        util::HarnessError::new(format!(
            "{}: {error} (`harness setup` makes it)",
            path.display()
        ))
    })?;
    let line = format!("works_as = \"{}\"", chosen.map_or("", |known| known.id));
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let Some(start) = lines.iter().position(|line| line.trim() == "[engineer]") else {
        bail!(
            "{} has no [engineer] table: add one with `{}`",
            path.display(),
            line
        );
    };
    let end = lines[start + 1..]
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .map_or(lines.len(), |at| start + 1 + at);
    let is_ours = |line: &String| {
        line.split('=')
            .next()
            .is_some_and(|key| key.trim() == "works_as")
    };
    match (start + 1..end).find(|&at| is_ours(&lines[at])) {
        Some(at) => lines[at] = line,
        None => lines.insert(start + 1, line),
    }
    util::atomic_write(&path, &(lines.join("\n") + "\n"), 0o600)?;
    config::reload_engineer()?;
    Ok(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::layer_rank;
    use crate::testutil::Home;

    #[test]
    fn a_position_moves_layers_and_never_what_a_change_calls_for() {
        for known in &POSITIONS {
            assert!(
                known.owns.is_empty() || layer_rank(known.owns).is_some(),
                "{}",
                known.id
            );
            assert!(
                crate::report::audience(known.reader).is_ok(),
                "{}",
                known.id
            );
            for (id, from) in known.from {
                assert!(
                    crate::fundamentals::FUNDAMENTALS
                        .iter()
                        .any(|basic| basic.id == *id),
                    "{} {}",
                    known.id,
                    id
                );
                assert!(
                    from.is_empty() || layer_rank(from).is_some(),
                    "{} {}",
                    known.id,
                    id
                );
                assert!(
                    *id != "tested",
                    "nobody's position makes an untested change fine"
                );
            }
        }
        assert!(named("ceo").is_err());
        assert_eq!(
            asked_from(named("founder").unwrap(), "agreed", "cross_org"),
            ""
        );
        assert_eq!(
            asked_from(named("founder").unwrap(), "rollback", "module"),
            "module"
        );
    }

    #[test]
    fn choosing_one_keeps_the_rest_of_the_file() {
        let _home = Home::new("position-");
        let path = paths::engineer_config_in(&paths::home());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = "# mine\n[engineer]\nid = \"ada\"\n\n[notify]\n# works_as = \"not this\"\ncommand = \"say\"\n";
        std::fs::write(&path, text).unwrap();
        choose("Founder").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text.replace("[engineer]\n", "[engineer]\nworks_as = \"founder\"\n")
        );
        assert_eq!(current().unwrap().id, "founder");
        assert!(choose("ceo").is_err());
        choose("none").unwrap();
        assert!(current().is_none());
        assert_eq!(
            std::fs::read_to_string(&path)
                .unwrap()
                .matches("works_as")
                .count(),
            2
        );
    }
}
