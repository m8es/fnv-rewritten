//! The physics an SMP XML file describes (`<system>`), as the framework
//! reads it: top to bottom, with defaults in scope.
//!
//! * `bone-default`, `per-vertex-shape-default`, `per-triangle-shape-default`,
//!   `generic-constraint-default`, `stiffspring-constraint-default` and
//!   `conetwist-constraint-default` give values to the elements of their
//!   kind that come after them. A default may have a `name`; one without is
//!   the kind's current default (a later one replaces it for what
//!   follows). `extends` names another default of the kind to start from;
//!   an element's `template` names the default it starts from instead of
//!   the current unnamed one. An element's own children override.
//! * `bone` (by `name`, the skeleton node it moves), `per-vertex-shape` and
//!   `per-triangle-shape` (by `name`, the mesh shape they collide with),
//!   and constraints between two bodies (`bodyA`, `bodyB`), alone or in a
//!   `constraint-group`.
//! * Values: single numbers are element text and may use a comma as the
//!   decimal mark; vectors are `x`, `y`, `z` attributes; transforms have a
//!   `basis` (a quaternion: `x`, `y`, `z`, `w`) and an `origin` (a
//!   vector); booleans are `true`/`false` (or 1/0). A value that cannot be
//!   read keeps its default and is reported in [`System::warnings`].
//!
//! Defaults for values a file leaves out are the framework's (which are
//! the Bullet physics library's): see each field. Reusable macros
//! (`pattern-default`, `pattern`, `repeat`) are expanded first
//! ([`crate::macros`]).

use crate::xml::{self, Element};
use std::collections::HashMap;

/// An `x`, `y`, `z` vector.
pub type Vec3 = [f32; 3];

/// A rigid transform: rotation as a quaternion (x, y, z, w) and a
/// translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub rotation: [f32; 4],
    pub translation: Vec3,
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        rotation: [0.0, 0.0, 0.0, 1.0],
        translation: [0.0; 3],
    };
}

/// A body on a skeleton node.
#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    /// 0 (or unset): the body only follows the animation.
    pub mass: f32,
    pub inertia: Vec3,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub friction: f32,
    pub rolling_friction: f32,
    pub restitution: f32,
    pub margin_multiplier: f32,
    pub gravity_factor: f32,
    pub wind_factor: f32,
    pub center_of_mass: Transform,
    pub can_collide_with_bone: Vec<String>,
    pub no_collide_with_bone: Vec<String>,
}

/// Which kind of collision shape a mesh shape becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    /// A sphere at every vertex.
    PerVertex,
    /// A prism over every triangle.
    PerTriangle,
}

/// Collision built from a skinned shape of the mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub kind: ShapeKind,
    /// The mesh shape, by name.
    pub name: String,
    pub margin: f32,
    /// How deep a per-triangle shape may be pushed into (may be negative).
    pub penetration: f32,
    pub tags: Vec<String>,
    pub can_collide_with_tag: Vec<String>,
    pub no_collide_with_tag: Vec<String>,
    pub can_collide_with_bone: Vec<String>,
    pub no_collide_with_bone: Vec<String>,
    /// Vertices weighted below this to a bone do not collide for it.
    pub weight_threshold: Vec<(String, f32)>,
    pub wind_factor: f32,
}

/// The settings of a generic 6-degree-of-freedom spring constraint.
#[derive(Debug, Clone, PartialEq)]
pub struct Generic {
    pub frame_in_a: Option<Transform>,
    pub frame_in_b: Option<Transform>,
    pub linear_lower_limit: Vec3,
    pub linear_upper_limit: Vec3,
    pub angular_lower_limit: Vec3,
    pub angular_upper_limit: Vec3,
    pub linear_stiffness: Vec3,
    pub angular_stiffness: Vec3,
    pub linear_damping: Vec3,
    pub angular_damping: Vec3,
    pub linear_equilibrium: Vec3,
    pub angular_equilibrium: Vec3,
    pub linear_bounce: Vec3,
    pub angular_bounce: Vec3,
    pub enable_linear_springs: bool,
    pub enable_angular_springs: bool,
    pub linear_stiffness_limited: bool,
    pub angular_stiffness_limited: bool,
    pub linear_motors: bool,
    pub angular_motors: bool,
    pub linear_servo_motors: bool,
    pub angular_servo_motors: bool,
    pub linear_target_velocity: Vec3,
    pub angular_target_velocity: Vec3,
    pub linear_max_motor_force: Vec3,
    pub angular_max_motor_force: Vec3,
}

/// What joins two bodies.
#[derive(Debug, Clone, PartialEq)]
pub enum Joint {
    Generic(Box<Generic>),
    /// Keeps the bodies' distance between factors of their rest distance.
    StiffSpring {
        min_distance_factor: f32,
        max_distance_factor: f32,
        stiffness: f32,
        damping: f32,
        equilibrium: f32,
    },
    /// A ball joint with a cone (two swing limits) and a twist limit.
    ConeTwist {
        frame_in_a: Option<Transform>,
        frame_in_b: Option<Transform>,
        swing_span1: f32,
        swing_span2: f32,
        twist_span: f32,
        limit_softness: f32,
        bias_factor: f32,
        relaxation_factor: f32,
    },
}

/// A constraint between two bodies, by bone name.
#[derive(Debug, Clone, PartialEq)]
pub struct Constraint {
    pub body_a: String,
    pub body_b: String,
    pub joint: Joint,
}

/// A `<system>`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct System {
    pub bones: Vec<Bone>,
    pub shapes: Vec<Shape>,
    pub constraints: Vec<Constraint>,
    /// Constraints declared in each `constraint-group` (indices into
    /// `constraints`).
    pub groups: Vec<Vec<usize>>,
    /// What was not understood, for the log.
    pub warnings: Vec<String>,
}

/// Why a file is not a physics system at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Xml(xml::Error),
    /// The root element is not `<system>` (the framework rejects the file).
    NotASystem(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Xml(e) => e.fmt(f),
            Error::NotASystem(root) => write!(f, "root element is <{root}>, not <system>"),
        }
    }
}

impl std::error::Error for Error {}

/// Read a physics XML file.
pub fn parse(bytes: &[u8]) -> Result<System, Error> {
    let root = xml::parse(bytes).map_err(Error::Xml)?;
    if root.name != "system" {
        return Err(Error::NotASystem(root.name));
    }
    let (root, expansion) = crate::macros::expand(&root);
    let mut reader = SystemReader::default();
    reader.system.warnings = expansion;
    reader.read(&root, None);
    Ok(reader.system)
}

/// Properties: child elements by name (later ones win), merged from a
/// default and the element itself.
type Props<'a> = Vec<&'a Element>;

#[derive(Default)]
struct SystemReader<'a> {
    system: System,
    /// Per default kind: named defaults, and the current unnamed one.
    named: HashMap<(&'static str, String), Props<'a>>,
    current: HashMap<&'static str, Props<'a>>,
}

/// The default kind an element takes its values from.
fn kind_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "bone" | "bone-default" => "bone",
        "per-vertex-shape" | "per-vertex-shape-default" => "per-vertex-shape",
        "per-triangle-shape" | "per-triangle-shape-default" => "per-triangle-shape",
        "generic-constraint" | "generic-constraint-default" => "generic-constraint",
        "stiffspring-constraint" | "stiffspring-constraint-default" => "stiffspring-constraint",
        "conetwist-constraint" | "conetwist-constraint-default" => "conetwist-constraint",
        _ => return None,
    })
}

impl<'a> SystemReader<'a> {
    fn warn(&mut self, message: String) {
        self.system.warnings.push(message);
    }

    /// The properties `element` starts from: its template, or the
    /// current default of its kind.
    fn base(&mut self, kind: &'static str, template: Option<&str>) -> Props<'a> {
        match template {
            Some(t) => match self.named.get(&(kind, t.to_string())) {
                Some(p) => p.clone(),
                None => {
                    self.warn(format!("{kind}: no default named {t:?}"));
                    Vec::new()
                }
            },
            None => self.current.get(kind).cloned().unwrap_or_default(),
        }
    }

    fn read(&mut self, parent: &'a Element, group: Option<usize>) {
        for e in parent.elements() {
            let name = e.name.as_str();
            let Some(kind) = kind_of(name) else {
                match name {
                    "constraint-group" => {
                        self.system.groups.push(Vec::new());
                        let g = self.system.groups.len() - 1;
                        self.read(e, Some(g));
                    }
                    // Macros were expanded before reading.
                    "pattern-default" | "pattern" | "repeat" | "patterns" => {}
                    "shape" => {
                        self.warn("<shape> reference shapes are not read yet".into());
                    }
                    other => self.warn(format!("unknown element <{other}>")),
                }
                continue;
            };
            if name.ends_with("-default") {
                let mut props = match e.attribute("extends") {
                    Some(parent) => self.base(kind, Some(parent)),
                    None => Vec::new(),
                };
                props.extend(e.elements());
                match e.attribute("name").filter(|n| !n.is_empty()) {
                    Some(n) => {
                        self.named.insert((kind, n.to_string()), props);
                    }
                    None => {
                        self.current.insert(kind, props);
                    }
                }
                continue;
            }
            let mut props = self.base(kind, e.attribute("template"));
            props.extend(e.elements());
            match kind {
                "bone" => self.bone(e, &props),
                "per-vertex-shape" => self.shape(e, &props, ShapeKind::PerVertex),
                "per-triangle-shape" => self.shape(e, &props, ShapeKind::PerTriangle),
                _ => self.constraint(e, kind, &props, group),
            }
        }
    }

    fn bone(&mut self, e: &Element, props: &Props<'_>) {
        let Some(name) = e.attribute("name") else {
            self.warn("<bone> without a name".into());
            return;
        };
        if self.system.bones.iter().any(|b| b.name == name) {
            self.warn(format!("bone {name:?} declared again; skipped"));
            return;
        }
        let mut v = Values::new(props, &mut self.system.warnings);
        let bone = Bone {
            name: name.to_string(),
            mass: v.float("mass", 0.0),
            inertia: v.vec3("inertia", [0.0; 3]),
            linear_damping: v.float("linearDamping", 0.0),
            angular_damping: v.float("angularDamping", 0.0),
            friction: v.float("friction", 0.5),
            rolling_friction: v.float("rollingFriction", 0.0),
            restitution: v.float("restitution", 0.0),
            margin_multiplier: v.float("margin-multiplier", 1.0),
            gravity_factor: v.float("gravity-factor", 1.0),
            wind_factor: v.float("wind-factor", 1.0),
            center_of_mass: v
                .transform("centerOfMassTransform")
                .unwrap_or(Transform::IDENTITY),
            can_collide_with_bone: v.all("can-collide-with-bone"),
            no_collide_with_bone: v.all("no-collide-with-bone"),
        };
        self.system.bones.push(bone);
    }

    fn shape(&mut self, e: &Element, props: &Props<'_>, kind: ShapeKind) {
        let Some(name) = e.attribute("name") else {
            self.warn(format!("<{}> without a name", e.name));
            return;
        };
        let mut v = Values::new(props, &mut self.system.warnings);
        let penetration = match v.text("penetration") {
            Some(_) => v.float("penetration", 1.0),
            None => v.float("prenetration", 1.0),
        };
        let weight_threshold = props
            .iter()
            .filter(|p| p.name == "weight-threshold")
            .filter_map(|p| Some((p.attribute("bone")?.to_string(), flex_float(&p.text())?)))
            .collect();
        let shape = Shape {
            kind,
            name: name.to_string(),
            margin: v.float("margin", 1.0),
            penetration,
            tags: v.all("tag"),
            can_collide_with_tag: v.all("can-collide-with-tag"),
            no_collide_with_tag: v.all("no-collide-with-tag"),
            can_collide_with_bone: v.all("can-collide-with-bone"),
            no_collide_with_bone: v.all("no-collide-with-bone"),
            weight_threshold,
            wind_factor: v.float("wind-factor", 1.0),
        };
        self.system.shapes.push(shape);
    }

    fn constraint(
        &mut self,
        e: &Element,
        kind: &'static str,
        props: &Props<'_>,
        group: Option<usize>,
    ) {
        let (Some(a), Some(b)) = (e.attribute("bodyA"), e.attribute("bodyB")) else {
            self.warn(format!("<{}> without bodyA and bodyB", e.name));
            return;
        };
        let mut v = Values::new(props, &mut self.system.warnings);
        let joint = match kind {
            "generic-constraint" => Joint::Generic(Box::new(Generic {
                frame_in_a: v.transform("frameInA"),
                frame_in_b: v.transform("frameInB"),
                linear_lower_limit: v.vec3("linearLowerLimit", [1.0; 3]),
                linear_upper_limit: v.vec3("linearUpperLimit", [-1.0; 3]),
                angular_lower_limit: v.vec3("angularLowerLimit", [1.0; 3]),
                angular_upper_limit: v.vec3("angularUpperLimit", [-1.0; 3]),
                linear_stiffness: v.vec3("linearStiffness", [0.0; 3]),
                angular_stiffness: v.vec3("angularStiffness", [0.0; 3]),
                linear_damping: v.vec3("linearDamping", [0.0; 3]),
                angular_damping: v.vec3("angularDamping", [0.0; 3]),
                linear_equilibrium: v.vec3("linearEquilibrium", [0.0; 3]),
                angular_equilibrium: v.vec3("angularEquilibrium", [0.0; 3]),
                linear_bounce: v.vec3("linearBounce", [0.0; 3]),
                angular_bounce: v.vec3("angularBounce", [0.0; 3]),
                enable_linear_springs: v.bool("enableLinearSprings", true),
                enable_angular_springs: v.bool("enableAngularSprings", true),
                linear_stiffness_limited: v.bool("linearStiffnessLimited", true),
                angular_stiffness_limited: v.bool("angularStiffnessLimited", true),
                linear_motors: v.bool("linearMotors", false),
                angular_motors: v.bool("angularMotors", false),
                linear_servo_motors: v.bool("linearServoMotors", false),
                angular_servo_motors: v.bool("angularServoMotors", false),
                linear_target_velocity: v.vec3("linearTargetVelocity", [0.0; 3]),
                angular_target_velocity: v.vec3("angularTargetVelocity", [0.0; 3]),
                linear_max_motor_force: v.vec3("linearMaxMotorForce", [0.0; 3]),
                angular_max_motor_force: v.vec3("angularMaxMotorForce", [0.0; 3]),
            })),
            "stiffspring-constraint" => Joint::StiffSpring {
                min_distance_factor: v.float("minDistanceFactor", 1.0),
                max_distance_factor: v.float("maxDistanceFactor", 1.0),
                stiffness: v.float("stiffness", 0.0),
                damping: v.float("damping", 0.0),
                equilibrium: v.float("equilibrium", 0.5),
            },
            // Bullet's cone-twist limits: two swing spans (about Z, then
            // Y) and the twist span (about X).
            _ => Joint::ConeTwist {
                frame_in_a: v.transform("frameInA"),
                frame_in_b: v.transform("frameInB"),
                swing_span1: v.float("limitZ", 0.0),
                swing_span2: v.float("limitY", 0.0),
                twist_span: v.float("limitX", 0.0),
                limit_softness: v.float("limitSoftness", 1.0),
                bias_factor: v.float("biasFactor", 0.3),
                relaxation_factor: v.float("relaxationFactor", 1.0),
            },
        };
        self.system.constraints.push(Constraint {
            body_a: a.to_string(),
            body_b: b.to_string(),
            joint,
        });
        if let Some(g) = group.and_then(|g| self.system.groups.get_mut(g)) {
            g.push(self.system.constraints.len() - 1);
        }
    }
}

/// Where the framework looks for its fallback list (`defaultBBPs.xml`),
/// in the Data folder: the New Vegas plugin's folder first, then
/// Skyrim's layout as ported files keep it.
pub const DEFAULT_BBPS: [&str; 2] = [
    "nvse\\plugins\\hdtskinnedmeshconfigs\\defaultbbps.xml",
    "skse\\plugins\\hdtskinnedmeshconfigs\\defaultbbps.xml",
];

/// The fallback list: physics files for meshes that do not name one,
/// by shape name. `<map shape="…" file="…"/>` maps a shape; `<remap
/// target="…">` lists `<source priority="…">name</source>` alternatives
/// that count as the target name (higher priority first).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DefaultBbps {
    pub maps: Vec<(String, String)>,
    /// (target, [(priority, source)]).
    pub remaps: Vec<(String, Vec<(i32, String)>)>,
}

impl DefaultBbps {
    /// Read a fallback list (any root element; its `map` and `remap`
    /// children count).
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let root = xml::parse(bytes).map_err(Error::Xml)?;
        let mut list = DefaultBbps::default();
        for e in root.elements() {
            match e.name.as_str() {
                "map" => {
                    if let (Some(shape), Some(file)) = (e.attribute("shape"), e.attribute("file")) {
                        list.maps.push((shape.to_string(), file.to_string()));
                    }
                }
                "remap" => {
                    let Some(target) = e.attribute("target") else {
                        continue;
                    };
                    let mut sources: Vec<(i32, String)> = e
                        .elements()
                        .filter(|s| s.name == "source")
                        .map(|s| {
                            let priority = s
                                .attribute("priority")
                                .and_then(|p| p.trim().parse().ok())
                                .unwrap_or(0);
                            (priority, s.text())
                        })
                        .collect();
                    sources.sort_by_key(|(p, _)| std::cmp::Reverse(*p));
                    list.remaps.push((target.to_string(), sources));
                }
                _ => {}
            }
        }
        Ok(list)
    }

    /// The physics file for a mesh with these shapes (in the mesh's
    /// order): the first shape that is mapped, directly or through a
    /// remap, wins.
    pub fn file_for<'a>(&self, shapes: impl IntoIterator<Item = &'a str>) -> Option<&str> {
        for shape in shapes {
            if let Some((_, f)) = self.maps.iter().find(|(s, _)| s == shape) {
                return Some(f);
            }
            for (target, sources) in &self.remaps {
                if sources.iter().any(|(_, s)| s == shape) {
                    if let Some((_, f)) = self.maps.iter().find(|(s, _)| s == target) {
                        return Some(f);
                    }
                }
            }
        }
        None
    }
}

/// A number as the framework reads it: a dot or a comma as the decimal
/// mark.
pub fn flex_float(text: &str) -> Option<f32> {
    let t = text.trim().replace(',', ".");
    t.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Typed reads from merged properties, the last of a name winning.
struct Values<'p, 'w> {
    props: &'p Props<'p>,
    warnings: &'w mut Vec<String>,
}

impl<'p, 'w> Values<'p, 'w> {
    fn new(props: &'p Props<'p>, warnings: &'w mut Vec<String>) -> Self {
        Self { props, warnings }
    }

    fn last(&self, name: &str) -> Option<&'p Element> {
        self.props.iter().rev().find(|p| p.name == name).copied()
    }

    fn text(&self, name: &str) -> Option<String> {
        self.last(name).map(|e| e.text())
    }

    fn all(&self, name: &str) -> Vec<String> {
        self.props
            .iter()
            .filter(|p| p.name == name)
            .map(|p| p.text())
            .filter(|t| !t.is_empty())
            .collect()
    }

    fn float(&mut self, name: &str, default: f32) -> f32 {
        match self.text(name) {
            Some(t) => flex_float(&t).unwrap_or_else(|| {
                self.warnings.push(format!("<{name}>: not a number: {t:?}"));
                default
            }),
            None => default,
        }
    }

    fn bool(&mut self, name: &str, default: bool) -> bool {
        match self.text(name).as_deref() {
            Some("true" | "1") => true,
            Some("false" | "0") => false,
            Some(other) => {
                self.warnings
                    .push(format!("<{name}>: not true or false: {other:?}"));
                default
            }
            None => default,
        }
    }

    fn xyz(e: &Element, keys: &[&str]) -> Option<Vec<f32>> {
        keys.iter()
            .map(|k| e.attribute(k).and_then(flex_float))
            .collect()
    }

    fn vec3(&mut self, name: &str, default: Vec3) -> Vec3 {
        let Some(e) = self.last(name) else {
            return default;
        };
        match Self::xyz(e, &["x", "y", "z"]) {
            Some(v) => [v[0], v[1], v[2]],
            None => {
                // A single number inside a constraint means all three.
                match flex_float(&e.text()) {
                    Some(f) => [f; 3],
                    None => {
                        self.warnings.push(format!("<{name}>: not a vector"));
                        default
                    }
                }
            }
        }
    }

    fn transform(&mut self, name: &str) -> Option<Transform> {
        let e = self.last(name)?;
        let mut t = Transform::IDENTITY;
        for part in e.elements() {
            match part.name.as_str() {
                "basis" => match Self::xyz(part, &["x", "y", "z", "w"]) {
                    Some(q) => t.rotation = [q[0], q[1], q[2], q[3]],
                    None => self.warnings.push(format!("<{name}>: bad <basis>")),
                },
                "origin" => match Self::xyz(part, &["x", "y", "z"]) {
                    Some(o) => t.translation = [o[0], o[1], o[2]],
                    None => self.warnings.push(format!("<{name}>: bad <origin>")),
                },
                other => self
                    .warnings
                    .push(format!("<{name}>: <{other}> is not read yet")),
            }
        }
        Some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPE: &str = r#"<?xml version="1.0"?>
<system>
  <bone-default><mass>1</mass><linearDamping>0,2</linearDamping></bone-default>
  <bone-default name="heavy"><mass>5</mass></bone-default>
  <bone-default name="heavier" extends="heavy"><inertia x="1" y="2" z="3"/></bone-default>
  <bone name="Bip01 Spine2"><mass>0</mass></bone>
  <bone name="Cape1"/>
  <bone name="Cape2" template="heavier"/>
  <bone name="Cape1"><mass>9</mass></bone>
  <bone-default><mass>2</mass></bone-default>
  <bone name="Cape3"/>
  <generic-constraint-default>
    <angularStiffness x="10" y="10" z="10"/>
  </generic-constraint-default>
  <constraint-group>
    <generic-constraint bodyA="Bip01 Spine2" bodyB="Cape1">
      <linearStiffness x="1" y="2" z="3"/>
      <frameInB><basis x="0" y="0" z="0" w="1"/><origin x="0" y="0" z="-5,5"/></frameInB>
    </generic-constraint>
    <stiffspring-constraint bodyA="Cape1" bodyB="Cape2"><stiffness>3</stiffness></stiffspring-constraint>
  </constraint-group>
  <conetwist-constraint bodyA="Cape2" bodyB="Cape3"><limitZ>0.5</limitZ></conetwist-constraint>
  <per-triangle-shape name="CapeMesh">
    <margin>0.5</margin><prenetration>-1</prenetration>
    <tag>cape</tag><no-collide-with-tag>cape</no-collide-with-tag>
    <weight-threshold bone="Cape1">0.1</weight-threshold>
  </per-triangle-shape>
  <per-vertex-shape name="Body"><tag>body</tag></per-vertex-shape>
  <wobble/>
</system>"#;

    #[test]
    fn defaults_templates_and_overrides() {
        let s = parse(CAPE.as_bytes()).unwrap();
        let bone = |n: &str| s.bones.iter().find(|b| b.name == n).unwrap();
        assert_eq!(bone("Bip01 Spine2").mass, 0.0);
        assert_eq!(bone("Bip01 Spine2").linear_damping, 0.2);
        // Declared twice: the first stands.
        assert_eq!(bone("Cape1").mass, 1.0);
        assert_eq!(s.bones.len(), 4);
        // From the named default, through `extends`, not the unnamed one.
        assert_eq!(bone("Cape2").mass, 5.0);
        assert_eq!(bone("Cape2").inertia, [1.0, 2.0, 3.0]);
        assert_eq!(bone("Cape2").linear_damping, 0.0);
        // A later unnamed default replaces the earlier one.
        assert_eq!(bone("Cape3").mass, 2.0);
        assert_eq!(bone("Cape3").friction, 0.5);

        assert_eq!(s.constraints.len(), 3);
        let Joint::Generic(g) = &s.constraints[0].joint else {
            panic!()
        };
        assert_eq!(g.linear_stiffness, [1.0, 2.0, 3.0]);
        assert_eq!(g.angular_stiffness, [10.0; 3]);
        assert_eq!(g.angular_lower_limit, [1.0; 3]);
        assert!(g.enable_linear_springs);
        assert_eq!(g.frame_in_b.unwrap().translation, [0.0, 0.0, -5.5]);
        assert_eq!(g.frame_in_a, None);
        assert!(matches!(
            s.constraints[1].joint,
            Joint::StiffSpring { stiffness, .. } if stiffness == 3.0
        ));
        assert!(matches!(
            s.constraints[2].joint,
            Joint::ConeTwist { swing_span1, .. } if swing_span1 == 0.5
        ));
        assert_eq!(s.groups, vec![vec![0, 1]]);

        let cape = &s.shapes[0];
        assert_eq!(cape.kind, ShapeKind::PerTriangle);
        assert_eq!((cape.margin, cape.penetration), (0.5, -1.0));
        assert_eq!(cape.no_collide_with_tag, ["cape"]);
        assert_eq!(cape.weight_threshold, [("Cape1".to_string(), 0.1)]);
        assert_eq!(s.shapes[1].kind, ShapeKind::PerVertex);
        assert_eq!(
            s.warnings,
            [
                "bone \"Cape1\" declared again; skipped",
                "unknown element <wobble>"
            ]
        );
    }

    #[test]
    fn only_systems_are_physics() {
        assert!(matches!(
            parse(b"<physics/>"),
            Err(Error::NotASystem(r)) if r == "physics"
        ));
        assert!(matches!(parse(b"<system"), Err(Error::Xml(_))));
        let bad =
            parse(b"<system><bone name='a'><mass>heavy</mass></bone><bone/></system>").unwrap();
        assert_eq!(bad.bones[0].mass, 0.0);
        assert_eq!(bad.warnings.len(), 2);
    }

    #[test]
    fn the_fallback_list_maps_shapes_to_files() {
        let list = DefaultBbps::parse(
            br#"<default-bbps>
              <map shape="UpperBody" file="nvse\plugins\hdtSkinnedMeshConfigs\body.xml"/>
              <map shape="Cape" file="cape.xml"/>
              <remap target="Cape"><source priority="1">CapeLong</source><source priority="5">CapeShort</source></remap>
            </default-bbps>"#,
        )
        .unwrap();
        assert_eq!(list.remaps[0].1[0].1, "CapeShort", "highest priority first");
        assert_eq!(
            list.file_for(["Arms", "UpperBody"]),
            Some(r"nvse\plugins\hdtSkinnedMeshConfigs\body.xml")
        );
        assert_eq!(list.file_for(["CapeLong"]), Some("cape.xml"));
        assert_eq!(list.file_for(["Boots"]), None);
    }

    #[test]
    fn numbers_take_either_decimal_mark() {
        assert_eq!(flex_float("1,5"), Some(1.5));
        assert_eq!(flex_float(" -0.25 "), Some(-0.25));
        assert_eq!(flex_float("inf"), None);
        assert_eq!(flex_float(""), None);
    }

    #[test]
    fn corrupted_systems_never_panic() {
        fnv_testkit::fuzz(0x5A2, 20_000, &[CAPE.as_bytes().to_vec()], |d| {
            let _ = parse(&d);
        });
    }
}
