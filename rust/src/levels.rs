//! Skill kinds and career layers (P5–P10).
//!
//! Knowledge is sorted by *what it protects* (craft / stack / domain / site), not by
//! which git remote it was found in. Levels are which class of bug a channel no longer
//! writes; the formal ladder tops out at **P10** (`company`).

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::bail;
use crate::util::Result;

/// What a skill or evolved lesson protects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillKind {
    Craft,
    Stack,
    Domain,
    Site,
}

impl SkillKind {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "craft" | "general" => Ok(Self::Craft),
            "stack" => Ok(Self::Stack),
            "domain" => Ok(Self::Domain),
            "site" => Ok(Self::Site),
            other => bail!(
                "unknown skill kind `{other}`: want craft, stack, domain, or site \
                 (not \"which repo\")"
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Craft => "craft",
            Self::Stack => "stack",
            Self::Domain => "domain",
            Self::Site => "site",
        }
    }
}

impl fmt::Display for SkillKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Inside [`SkillKind::Domain`]: industry-shared vs org/product-custom.
///
/// Machine ids are `shared` / `custom`. Do **not** use `general` here — that word
/// aliases to [`SkillKind::Craft`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainScope {
    /// 通用域 — true for the problem class without org proper nouns.
    Shared,
    /// 定制域 — true only for this org/product's shape (default write path).
    Custom,
}

impl DomainScope {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "custom" | "customized" | "org" | "local" => Ok(Self::Custom),
            "shared" | "industry" | "common" => Ok(Self::Shared),
            "general" => bail!(
                "`general` means craft, not domain — use scope=shared (通用域) or \
                 scope=custom (定制域); see docs/skills-and-levels.md"
            ),
            other => bail!("unknown domain scope `{other}`: want shared or custom"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Custom => "custom",
        }
    }
}

impl fmt::Display for DomainScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Default for DomainScope {
    fn default() -> Self {
        Self::Custom
    }
}

/// Normative career layer. Display labels (P5–P10) come from the project's ladder map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Entry,
    Task,
    Module,
    /// P7: one service or bounded system. A task record keeps it as `system` (the name
    /// `docs/org-layers.md` and `tasks::LAYERS` use); `cross_module` is kept as an alias.
    #[serde(rename = "system", alias = "cross_module", alias = "cross-module")]
    CrossModule,
    CrossOrg,
    /// P9: product/platform direction.
    Platform,
    /// P10: a company's direction in technology, over years. The top of the ladder.
    Company,
}

impl Layer {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "entry" => Ok(Self::Entry),
            "task" | "p5" | "1-2" | "1_2" => Ok(Self::Task),
            "module" | "p6" | "2-1" | "2_1" => Ok(Self::Module),
            "system" | "cross_module" | "cross-module" | "p7" | "2-2" | "2_2" => {
                Ok(Self::CrossModule)
            }
            "cross_org" | "cross-org" | "p8" | "3-1" | "3_1" => Ok(Self::CrossOrg),
            "platform" | "product" | "p9" | "3-2" | "3_2" => Ok(Self::Platform),
            "company" | "p10" | "4-1" | "4_1" => Ok(Self::Company),
            other => bail!(
                "unknown layer `{other}`: want entry, task, module, system \
                 (cross_module), cross_org, platform, or company (P5–P10 / 1-2–4-1)"
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Entry => "entry",
            Self::Task => "task",
            Self::Module => "module",
            Self::CrossModule => "system",
            Self::CrossOrg => "cross_org",
            Self::Platform => "platform",
            Self::Company => "company",
        }
    }

    /// Default Alibaba-speech label when the project has not remapped the ladder.
    pub fn default_label(self) -> &'static str {
        match self {
            Self::Entry => "入职门槛",
            Self::Task => "P5",
            Self::Module => "P6",
            Self::CrossModule => "P7",
            Self::CrossOrg => "P8",
            Self::Platform => "P9",
            Self::Company => "P10",
        }
    }
}

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Default for Layer {
    fn default() -> Self {
        Self::Task
    }
}

/// Project ladder: maps normative layers to display names (and optional aliases).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ladder {
    pub id: String,
    pub entry: String,
    pub task: String,
    pub module: String,
    pub cross_module: String,
    pub cross_org: String,
    pub platform: String,
    pub company: String,
    pub aliases: LadderAliases,
}

impl Default for Ladder {
    fn default() -> Self {
        Self {
            id: "alibaba-p-series".to_string(),
            entry: "入职门槛".to_string(),
            task: "P5".to_string(),
            module: "P6".to_string(),
            cross_module: "P7".to_string(),
            cross_org: "P8".to_string(),
            platform: "P9".to_string(),
            company: "P10".to_string(),
            aliases: LadderAliases::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LadderAliases {
    pub task: String,
    pub module: String,
    pub cross_module: String,
    pub cross_org: String,
    pub platform: String,
    pub company: String,
}

impl Default for LadderAliases {
    fn default() -> Self {
        Self {
            task: "1-2".to_string(),
            module: "2-1".to_string(),
            cross_module: "2-2".to_string(),
            cross_org: "3-1".to_string(),
            platform: "3-2".to_string(),
            company: "4-1".to_string(),
        }
    }
}

impl Ladder {
    pub fn label(&self, layer: Layer) -> &str {
        match layer {
            Layer::Entry => self.entry.as_str(),
            Layer::Task => self.task.as_str(),
            Layer::Module => self.module.as_str(),
            Layer::CrossModule => self.cross_module.as_str(),
            Layer::CrossOrg => self.cross_org.as_str(),
            Layer::Platform => self.platform.as_str(),
            Layer::Company => self.company.as_str(),
        }
    }

    pub fn alias(&self, layer: Layer) -> Option<&str> {
        let value = match layer {
            Layer::Entry => return None,
            Layer::Task => self.aliases.task.as_str(),
            Layer::Module => self.aliases.module.as_str(),
            Layer::CrossModule => self.aliases.cross_module.as_str(),
            Layer::CrossOrg => self.aliases.cross_org.as_str(),
            Layer::Platform => self.aliases.platform.as_str(),
            Layer::Company => self.aliases.company.as_str(),
        };
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    }

    pub fn format_grade(&self, layer: Layer) -> String {
        match self.alias(layer) {
            Some(alias) => format!("{} ({alias})", self.label(layer)),
            None => self.label(layer).to_string(),
        }
    }
}

/// One channel×domain×stack grade row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GradeProfile {
    pub domain: String,
    pub stack: String,
    pub layer: String,
    pub label: String,
}

impl Default for GradeProfile {
    fn default() -> Self {
        Self {
            domain: String::new(),
            stack: String::new(),
            layer: Layer::Task.as_str().to_string(),
            label: String::new(),
        }
    }
}

impl GradeProfile {
    pub fn parsed_layer(&self) -> Result<Layer> {
        Layer::parse(&self.layer)
    }
}

/// Where an evolved lesson may be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeepTarget {
    CraftPlaybook,
    StackPack { stack: String },
    DomainPack { domain: String, scope: DomainScope },
    SiteTool,
}

/// Route a keep by skill kind. Refuses writing domain/stack into craft.
///
/// Domain keeps default to [`DomainScope::Custom`] when `scope` is empty — promotion
/// to shared is a later, evidence-backed step.
pub fn route_keep(kind: SkillKind, stack: &str, domain: &str, scope: &str) -> Result<KeepTarget> {
    match kind {
        SkillKind::Craft => Ok(KeepTarget::CraftPlaybook),
        SkillKind::Stack => {
            if stack.trim().is_empty() {
                bail!("stack keep needs --stack <id> (e.g. go, java, typescript)");
            }
            Ok(KeepTarget::StackPack {
                stack: stack.trim().to_string(),
            })
        }
        SkillKind::Domain => {
            if domain.trim().is_empty() {
                bail!("domain keep needs --domain <id> (problem domain, not a git path)");
            }
            let scope = DomainScope::parse(scope)?;
            Ok(KeepTarget::DomainPack {
                domain: domain.trim().to_string(),
                scope,
            })
        }
        SkillKind::Site => Ok(KeepTarget::SiteTool),
    }
}

/// Criteria checklist text for promoting custom → shared (no auto-promote).
pub fn shared_promotion_gate(
    noun_strip_ok: bool,
    second_witness: bool,
    falsifier: bool,
) -> Result<()> {
    if noun_strip_ok && second_witness && falsifier {
        return Ok(());
    }
    let mut missing = Vec::new();
    if !noun_strip_ok {
        missing.push("noun-strip (rule stated without org/table/partner names)");
    }
    if !second_witness {
        missing.push("second witness (another product line or owner declaration)");
    }
    if !falsifier {
        missing.push("falsifier (what would prove the shared rule wrong)");
    }
    bail!("refuse promote custom→shared until: {}", missing.join("; "))
}

/// Refuse a keep that would smuggle the wrong kind into a craft playbook path.
pub fn refuse_craft_contamination(kind: SkillKind, destination_is_craft: bool) -> Result<()> {
    if destination_is_craft && kind != SkillKind::Craft {
        bail!(
            "refusing to write {kind} into a craft playbook — route to a {kind} pack \
             (or site tools); see docs/skills-and-levels.md"
        );
    }
    Ok(())
}

/// Brief line for layer + ladder labels.
pub fn brief_grade_line(layer: Layer, ladder: &Ladder) -> String {
    format!(
        "Level: {} — {} [layer={}]; ladder tops at P10 (company).",
        ladder.format_grade(layer),
        layer.default_label(),
        layer.as_str()
    )
}

/// Reminder to classify the problem at kind + layer before patching (升维).
pub fn brief_problem_identify_line() -> &'static str {
    "Problem: classify kind (craft/stack/domain/site) and layer; fix at task.layer \
     minimum — if the cause is higher, escalate before more code (no down-level patch)."
}

/// Suggested loads shown in the brief (names only; discovery is project-side).
pub fn brief_skill_hints(domains: &[String], stacks: &[String]) -> String {
    let mut parts = vec!["craft: harness playbooks (`harness playbook`)".to_string()];
    if !stacks.is_empty() {
        parts.push(format!("stack packs: {}", stacks.join(", ")));
    }
    if !domains.is_empty() {
        parts.push(format!("domain packs: {}", domains.join(", ")));
    }
    parts.push("site: this repo's `.harness/tools`".to_string());
    format!("Skills: {}.", parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ladder_written_before_p10_keeps_its_names_and_gains_the_new_one() {
        let ladder: Ladder =
            toml::from_str("platform = \"L9\"\n[aliases]\nplatform = \"\"\n").unwrap();
        assert_eq!(ladder.format_grade(Layer::Platform), "L9");
        assert_eq!(ladder.format_grade(Layer::Company), "P10 (4-1)");
    }

    #[test]
    fn ladder_defaults_include_p9() {
        let ladder = Ladder::default();
        assert_eq!(ladder.label(Layer::Platform), "P9");
        assert_eq!(ladder.alias(Layer::Platform), Some("3-2"));
        assert_eq!(ladder.label(Layer::CrossModule), "P7");
        assert_eq!(ladder.label(Layer::CrossOrg), "P8");
    }

    #[test]
    fn parse_p_labels() {
        assert_eq!(Layer::parse("P7").unwrap(), Layer::CrossModule);
        assert_eq!(Layer::parse("system").unwrap(), Layer::CrossModule);
        assert_eq!(Layer::parse("cross_module").unwrap(), Layer::CrossModule);
        assert_eq!(Layer::CrossModule.as_str(), "system");
        assert_eq!(Layer::parse("p8").unwrap(), Layer::CrossOrg);
        assert_eq!(Layer::parse("P9").unwrap(), Layer::Platform);
        assert_eq!(Layer::parse("platform").unwrap(), Layer::Platform);
        // ByteDance grade aliases 1-2..3-2
        assert_eq!(Layer::parse("1-2").unwrap(), Layer::Task);
        assert_eq!(Layer::parse("2-1").unwrap(), Layer::Module);
        assert_eq!(Layer::parse("2-2").unwrap(), Layer::CrossModule);
        assert_eq!(Layer::parse("3-1").unwrap(), Layer::CrossOrg);
        assert_eq!(Layer::parse("3-2").unwrap(), Layer::Platform);
        assert_eq!(Layer::parse("4-1").unwrap(), Layer::Company);
        for layer in crate::tasks::LAYERS {
            let known = Layer::parse(layer).unwrap();
            assert_eq!(
                (known.as_str(), known.default_label()),
                (layer, crate::tasks::layer_code(layer))
            );
        }
    }

    #[test]
    fn layers_order_to_platform() {
        assert!(Layer::Entry < Layer::Task);
        assert!(Layer::Task < Layer::Module);
        assert!(Layer::Module < Layer::CrossModule);
        assert!(Layer::CrossModule < Layer::CrossOrg);
        assert!(Layer::CrossOrg < Layer::Platform);
        assert!(Layer::Platform < Layer::Company);
    }

    #[test]
    fn route_keep_requires_ids() {
        assert!(route_keep(SkillKind::Stack, "", "", "").is_err());
        assert!(route_keep(SkillKind::Domain, "", "", "").is_err());
        assert_eq!(
            route_keep(SkillKind::Stack, "go", "", "").unwrap(),
            KeepTarget::StackPack {
                stack: "go".to_string()
            }
        );
        assert_eq!(
            route_keep(SkillKind::Domain, "", "payments", "").unwrap(),
            KeepTarget::DomainPack {
                domain: "payments".to_string(),
                scope: DomainScope::Custom,
            }
        );
        assert_eq!(
            route_keep(SkillKind::Domain, "", "payments", "shared").unwrap(),
            KeepTarget::DomainPack {
                domain: "payments".to_string(),
                scope: DomainScope::Shared,
            }
        );
        assert_eq!(
            route_keep(SkillKind::Site, "", "", "").unwrap(),
            KeepTarget::SiteTool
        );
    }

    #[test]
    fn domain_scope_rejects_general_word() {
        assert!(DomainScope::parse("general").is_err());
        assert_eq!(
            DomainScope::parse("customized").unwrap(),
            DomainScope::Custom
        );
        assert_eq!(DomainScope::parse("industry").unwrap(), DomainScope::Shared);
    }

    #[test]
    fn promote_to_shared_needs_three_checks() {
        assert!(shared_promotion_gate(true, true, true).is_ok());
        assert!(shared_promotion_gate(true, false, true).is_err());
    }

    #[test]
    fn refuse_domain_into_craft() {
        assert!(refuse_craft_contamination(SkillKind::Domain, true).is_err());
        assert!(refuse_craft_contamination(SkillKind::Stack, true).is_err());
        assert!(refuse_craft_contamination(SkillKind::Craft, true).is_ok());
        assert!(refuse_craft_contamination(SkillKind::Domain, false).is_ok());
    }

    #[test]
    fn general_alias_means_craft() {
        assert_eq!(SkillKind::parse("general").unwrap(), SkillKind::Craft);
    }

    #[test]
    fn brief_mentions_p9() {
        let line = brief_grade_line(Layer::Platform, &Ladder::default());
        assert!(line.contains("P9"));
        assert!(line.contains("platform"));
    }

    #[test]
    fn identify_line_mentions_escalate() {
        assert!(brief_problem_identify_line().contains("escalate"));
        assert!(brief_problem_identify_line().contains("craft"));
    }
}
