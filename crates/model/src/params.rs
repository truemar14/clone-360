//! User and model parameters with a dependency graph.
//!
//! Every numeric input in the design is a [`Parameter`]: user parameters are the named
//! values the user creates in the parameters dialog (`width = 40 mm`), model parameters are
//! created by features and sketch dimensions (`d1`, `d2`, ...). Parameters reference each
//! other by name in their expressions, which forms a dependency graph. Edits that would
//! create a cycle are rejected; cycles that arrive in a loaded file are reported per
//! parameter instead of hanging evaluation.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::expr::{self, EvalSettings, Expr, ExprError, Scope, Value};
use crate::ids::{FeatureId, ParamId};
use crate::units::{Dimension, Unit};

/// Who owns a parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    /// Created by the user; lives until the user deletes it.
    User,
    /// Created by a feature or sketch dimension; deleted with its owner.
    Model {
        /// The owning feature, once the feature has been added to the timeline.
        owner: Option<FeatureId>,
    },
}

/// A named value defined by an expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    /// Stable id.
    pub id: ParamId,
    /// Name used to reference it from other expressions.
    pub name: String,
    /// Expression text exactly as the user typed it.
    pub expression: String,
    /// Unit the value is expected in and displayed with; also fixes its dimension.
    pub unit: Unit,
    /// Free-text comment.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// User or model parameter.
    pub kind: ParamKind,
    /// Shown in the favourites list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
}

/// Errors from editing or evaluating parameters.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ParamError {
    /// No parameter with this id exists.
    #[error("parameter {0} does not exist")]
    NotFound(ParamId),
    /// The name is not a valid identifier or is reserved.
    #[error("`{0}` is not a valid parameter name")]
    InvalidName(String),
    /// Another parameter already uses the name.
    #[error("a parameter named `{0}` already exists")]
    DuplicateName(String),
    /// The expression does not parse or evaluate.
    #[error("{name}: {error}")]
    Expression {
        /// The parameter whose expression failed.
        name: String,
        /// The underlying error.
        error: ExprError,
    },
    /// The expression would make parameters depend on themselves.
    #[error("circular reference: {}", .0.join(" → "))]
    Cycle(Vec<String>),
    /// The parameter is still referenced by others.
    #[error("`{name}` is used by {}", .used_by.join(", "))]
    InUse {
        /// The parameter being removed.
        name: String,
        /// Names of parameters that reference it.
        used_by: Vec<String>,
    },
}

/// All parameters of a document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ParameterTable {
    params: BTreeMap<ParamId, Parameter>,
    /// Next number for auto-named model parameters (`d1`, `d2`, ...).
    next_model_index: u32,
    /// Last evaluation result per parameter (internal units). Derived, never saved.
    #[serde(skip)]
    values: BTreeMap<ParamId, Result<f64, ParamError>>,
}

impl ParameterTable {
    /// Look up a parameter.
    pub fn get(&self, id: ParamId) -> Option<&Parameter> {
        self.params.get(&id)
    }

    /// Find a parameter by name.
    pub fn by_name(&self, name: &str) -> Option<&Parameter> {
        self.params.values().find(|p| p.name == name)
    }

    /// All parameters in id order.
    pub fn iter(&self) -> impl Iterator<Item = &Parameter> {
        self.params.values()
    }

    /// User parameters only.
    pub fn user_parameters(&self) -> impl Iterator<Item = &Parameter> {
        self.params.values().filter(|p| p.kind == ParamKind::User)
    }

    /// Number of parameters.
    pub fn len(&self) -> usize {
        self.params.len()
    }

    /// Whether there are no parameters.
    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }

    /// The value from the last [`evaluate`](Self::evaluate), in internal units.
    pub fn value(&self, id: ParamId) -> Result<f64, ParamError> {
        self.values
            .get(&id)
            .cloned()
            .unwrap_or(Err(ParamError::NotFound(id)))
    }

    /// Reserve the next auto-generated model parameter name (`d1`, `d2`, ...).
    pub(crate) fn next_model_name(&mut self) -> String {
        loop {
            self.next_model_index += 1;
            let name = format!("d{}", self.next_model_index);
            if self.by_name(&name).is_none() {
                return name;
            }
        }
    }

    /// Check that `name` can be used by parameter `id` (or a new parameter if `None`).
    pub fn validate_name(&self, name: &str, id: Option<ParamId>) -> Result<(), ParamError> {
        if !expr::is_identifier(name) || expr::is_reserved(name) {
            return Err(ParamError::InvalidName(name.to_string()));
        }
        match self.by_name(name) {
            Some(other) if Some(other.id) != id => Err(ParamError::DuplicateName(name.to_string())),
            _ => Ok(()),
        }
    }

    /// Check that `expression` is valid for parameter `id` (named `name`): it parses,
    /// references only existing parameters, and introduces no cycle.
    pub fn validate_expression(
        &self,
        id: ParamId,
        name: &str,
        expression: &str,
    ) -> Result<(), ParamError> {
        let parsed = Expr::parse(expression).map_err(|error| ParamError::Expression {
            name: name.to_string(),
            error,
        })?;
        let mut deps = Vec::new();
        for ident in parsed.identifiers() {
            if ident == name {
                return Err(ParamError::Cycle(vec![name.to_string(), name.to_string()]));
            }
            match self.by_name(&ident) {
                Some(p) => deps.push(p.id),
                None => {
                    return Err(ParamError::Expression {
                        name: name.to_string(),
                        error: ExprError::UnknownIdentifier(ident),
                    });
                }
            }
        }
        // A cycle exists if `id` is reachable from any new dependency.
        for dep in deps {
            if let Some(path) = self.path_between(dep, id) {
                let mut names = vec![name.to_string()];
                names.extend(path.iter().map(|p| self.params[p].name.clone()));
                return Err(ParamError::Cycle(names));
            }
        }
        Ok(())
    }

    /// Direct dependencies of a parameter (by resolving names in its expression).
    pub fn dependencies(&self, id: ParamId) -> Vec<ParamId> {
        let Some(param) = self.params.get(&id) else {
            return Vec::new();
        };
        let Ok(parsed) = Expr::parse(&param.expression) else {
            return Vec::new();
        };
        parsed
            .identifiers()
            .iter()
            .filter_map(|n| self.by_name(n).map(|p| p.id))
            .collect()
    }

    /// Parameters whose expressions reference `id` directly.
    pub fn dependents(&self, id: ParamId) -> Vec<ParamId> {
        self.params
            .keys()
            .copied()
            .filter(|&other| other != id && self.dependencies(other).contains(&id))
            .collect()
    }

    /// Path `from → ... → to` following dependency edges, if one exists.
    fn path_between(&self, from: ParamId, to: ParamId) -> Option<Vec<ParamId>> {
        let mut stack = vec![(from, vec![from])];
        let mut seen = BTreeSet::new();
        while let Some((node, path)) = stack.pop() {
            if node == to {
                return Some(path);
            }
            if !seen.insert(node) {
                continue;
            }
            for dep in self.dependencies(node) {
                let mut next = path.clone();
                next.push(dep);
                stack.push((dep, next));
            }
        }
        None
    }

    /// Add a parameter after validating its name and expression.
    pub(crate) fn insert(&mut self, param: Parameter) -> Result<(), ParamError> {
        self.validate_name(&param.name, Some(param.id))?;
        if self.params.contains_key(&param.id) {
            return Err(ParamError::DuplicateName(param.name));
        }
        self.validate_expression(param.id, &param.name, &param.expression)?;
        self.params.insert(param.id, param);
        Ok(())
    }

    /// Replace an existing parameter, returning the old version.
    #[cfg(test)]
    pub(crate) fn replace(&mut self, param: Parameter) -> Result<Parameter, ParamError> {
        Ok(self.replace_all(vec![param])?.remove(0))
    }

    /// Replace several existing parameters at once (a rename plus the expressions that
    /// reference it), validating the combined result. On error nothing changes. Returns
    /// the old versions in the same order.
    pub(crate) fn replace_all(
        &mut self,
        params: Vec<Parameter>,
    ) -> Result<Vec<Parameter>, ParamError> {
        let mut old = Vec::with_capacity(params.len());
        for param in &params {
            match self.params.get(&param.id) {
                Some(p) => old.push(p.clone()),
                None => return Err(ParamError::NotFound(param.id)),
            }
        }
        let changed: Vec<ParamId> = params.iter().map(|p| p.id).collect();
        for param in params {
            self.params.insert(param.id, param);
        }
        if let Err(e) = self.validate_after_replace(&changed) {
            for param in old {
                self.params.insert(param.id, param);
            }
            return Err(e);
        }
        Ok(old)
    }

    fn validate_after_replace(&self, changed: &[ParamId]) -> Result<(), ParamError> {
        for id in changed {
            let p = &self.params[id];
            self.validate_name(&p.name, Some(p.id))?;
            if self.params.values().filter(|o| o.name == p.name).count() > 1 {
                return Err(ParamError::DuplicateName(p.name.clone()));
            }
            self.validate_expression(p.id, &p.name, &p.expression)?;
        }
        // Every other expression must still resolve (e.g. after a rename).
        for p in self.params.values() {
            if let Ok(e) = Expr::parse(&p.expression) {
                for ident in e.identifiers() {
                    if self.by_name(&ident).is_none() {
                        let old_name = ident;
                        return Err(ParamError::InUse {
                            name: old_name,
                            used_by: vec![p.name.clone()],
                        });
                    }
                }
            }
        }
        Ok(())
    }

    /// Remove a parameter that nothing references, returning it.
    pub(crate) fn remove(&mut self, id: ParamId) -> Result<Parameter, ParamError> {
        let param = self.params.get(&id).ok_or(ParamError::NotFound(id))?;
        let used_by = self.users_of_name(&param.name);
        if !used_by.is_empty() {
            return Err(ParamError::InUse {
                name: param.name.clone(),
                used_by,
            });
        }
        self.values.remove(&id);
        Ok(self.params.remove(&id).expect("checked above"))
    }

    fn users_of_name(&self, name: &str) -> Vec<String> {
        self.params
            .values()
            .filter(|p| p.name != name)
            .filter(|p| Expr::parse(&p.expression).is_ok_and(|e| e.identifiers().contains(name)))
            .map(|p| p.name.clone())
            .collect()
    }

    /// The parameters to write for renaming `id` to `new_name`: the renamed parameter
    /// itself plus every parameter whose expression must be rewritten to the new name.
    pub fn rename_plan(&self, id: ParamId, new_name: &str) -> Result<Vec<Parameter>, ParamError> {
        let param = self.params.get(&id).ok_or(ParamError::NotFound(id))?;
        self.validate_name(new_name, Some(id))?;
        let mut renamed = param.clone();
        renamed.name = new_name.to_string();
        let mut out = vec![renamed];
        for other in self.params.values().filter(|p| p.id != id) {
            if let Some(rewritten) =
                expr::rename_identifier(&other.expression, &param.name, new_name)
                && rewritten != other.expression
            {
                let mut updated = other.clone();
                updated.expression = rewritten;
                out.push(updated);
            }
        }
        Ok(out)
    }

    /// Direct dependencies of every parameter, parsing each expression once.
    fn dependency_map(&self) -> HashMap<ParamId, Vec<ParamId>> {
        let by_name: HashMap<&str, ParamId> = self
            .params
            .values()
            .map(|p| (p.name.as_str(), p.id))
            .collect();
        self.params
            .values()
            .map(|p| {
                let deps = Expr::parse(&p.expression)
                    .map(|e| {
                        e.identifiers()
                            .iter()
                            .filter_map(|n| by_name.get(n.as_str()).copied())
                            .collect()
                    })
                    .unwrap_or_default();
                (p.id, deps)
            })
            .collect()
    }

    /// Strongly connected components in dependency-first order (Tarjan).
    fn components(&self, deps: &HashMap<ParamId, Vec<ParamId>>) -> Vec<Vec<ParamId>> {
        struct State {
            index: usize,
            indices: HashMap<ParamId, usize>,
            low: HashMap<ParamId, usize>,
            stack: Vec<ParamId>,
            on_stack: BTreeSet<ParamId>,
            out: Vec<Vec<ParamId>>,
        }
        fn strongconnect(deps: &HashMap<ParamId, Vec<ParamId>>, v: ParamId, s: &mut State) {
            s.indices.insert(v, s.index);
            s.low.insert(v, s.index);
            s.index += 1;
            s.stack.push(v);
            s.on_stack.insert(v);
            for &w in &deps[&v] {
                if !s.indices.contains_key(&w) {
                    strongconnect(deps, w, s);
                    let lw = s.low[&w];
                    let lv = s.low.get_mut(&v).expect("visited");
                    *lv = (*lv).min(lw);
                } else if s.on_stack.contains(&w) {
                    let iw = s.indices[&w];
                    let lv = s.low.get_mut(&v).expect("visited");
                    *lv = (*lv).min(iw);
                }
            }
            if s.low[&v] == s.indices[&v] {
                let mut component = Vec::new();
                while let Some(w) = s.stack.pop() {
                    s.on_stack.remove(&w);
                    component.push(w);
                    if w == v {
                        break;
                    }
                }
                s.out.push(component);
            }
        }
        let mut s = State {
            index: 0,
            indices: HashMap::new(),
            low: HashMap::new(),
            stack: Vec::new(),
            on_stack: BTreeSet::new(),
            out: Vec::new(),
        };
        for &id in self.params.keys() {
            if !s.indices.contains_key(&id) {
                strongconnect(deps, id, &mut s);
            }
        }
        s.out
    }

    /// Groups of parameters that depend on each other in a loop. Empty for any table
    /// built through validated edits; non-empty only for hand-edited or corrupt files.
    pub fn cycles(&self) -> Vec<Vec<ParamId>> {
        let deps = self.dependency_map();
        self.components(&deps)
            .into_iter()
            .filter(|c| c.len() > 1 || deps[&c[0]].contains(&c[0]))
            .collect()
    }

    /// Evaluate every parameter in dependency order and cache the results.
    pub fn evaluate(&mut self, settings: &EvalSettings) {
        let mut results: BTreeMap<ParamId, Result<f64, ParamError>> = BTreeMap::new();
        let deps = self.dependency_map();
        let by_name: HashMap<&str, &Parameter> =
            self.params.values().map(|p| (p.name.as_str(), p)).collect();
        for component in self.components(&deps) {
            let cyclic = component.len() > 1 || deps[&component[0]].contains(&component[0]);
            if cyclic {
                let mut names: Vec<String> = component
                    .iter()
                    .map(|id| self.params[id].name.clone())
                    .collect();
                names.reverse();
                if let Some(first) = names.first().cloned() {
                    names.push(first);
                }
                for id in component {
                    results.insert(id, Err(ParamError::Cycle(names.clone())));
                }
                continue;
            }
            let id = component[0];
            let param = &self.params[&id];
            let scope = TableScope {
                by_name: &by_name,
                results: &results,
            };
            // A number typed without a unit means the parameter's own unit.
            let own = EvalSettings {
                length_unit: if param.unit.dimension() == Dimension::LENGTH {
                    param.unit
                } else {
                    settings.length_unit
                },
                angle_unit: if param.unit.dimension() == Dimension::ANGLE {
                    param.unit
                } else {
                    settings.angle_unit
                },
            };
            let value = Expr::parse(&param.expression)
                .and_then(|e| e.eval_as(param.unit.dimension(), &scope, &own))
                .map_err(|error| ParamError::Expression {
                    name: param.name.clone(),
                    error,
                });
            results.insert(id, value);
        }
        self.values = results;
    }
}

impl ParameterTable {
    /// Evaluate a free-standing expression (a tool input such as a fillet radius) against
    /// the current parameter values, in `unit`'s dimension and internal units. Bare numbers
    /// are in `unit`.
    pub fn evaluate_expression(
        &self,
        expression: &str,
        unit: Unit,
        settings: &EvalSettings,
    ) -> Result<f64, ExprError> {
        let by_name: HashMap<&str, &Parameter> =
            self.params.values().map(|p| (p.name.as_str(), p)).collect();
        let scope = TableScope {
            by_name: &by_name,
            results: &self.values,
        };
        let own = EvalSettings {
            length_unit: if unit.dimension() == Dimension::LENGTH {
                unit
            } else {
                settings.length_unit
            },
            angle_unit: if unit.dimension() == Dimension::ANGLE {
                unit
            } else {
                settings.angle_unit
            },
        };
        Expr::parse(expression)?.eval_as(unit.dimension(), &scope, &own)
    }
}

struct TableScope<'a> {
    by_name: &'a HashMap<&'a str, &'a Parameter>,
    results: &'a BTreeMap<ParamId, Result<f64, ParamError>>,
}

impl Scope for TableScope<'_> {
    fn lookup(&self, name: &str) -> Option<Result<Value, ExprError>> {
        let param = *self.by_name.get(name)?;
        Some(match self.results.get(&param.id) {
            Some(Ok(v)) => Ok(Value::new(*v, param.unit.dimension())),
            _ => Err(ExprError::Upstream(name.to_string())),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::IdAllocator;

    fn user(ids: &mut IdAllocator, name: &str, expression: &str, unit: Unit) -> Parameter {
        Parameter {
            id: ids.param(),
            name: name.into(),
            expression: expression.into(),
            unit,
            comment: String::new(),
            kind: ParamKind::User,
            favorite: false,
        }
    }

    #[test]
    fn evaluates_in_dependency_order_regardless_of_insertion_order() {
        let mut ids = IdAllocator::default();
        let mut t = ParameterTable::default();
        let width = user(&mut ids, "width", "40 mm", Unit::Millimeter);
        let height = user(&mut ids, "height", "width / 2", Unit::Millimeter);
        let area = user(&mut ids, "area", "width * height / 1 mm", Unit::Millimeter);
        let (w, h, a) = (width.id, height.id, area.id);
        t.insert(width).unwrap();
        t.insert(height).unwrap();
        t.insert(area).unwrap();
        t.evaluate(&EvalSettings::default());
        assert_eq!(t.value(w), Ok(40.0));
        assert_eq!(t.value(h), Ok(20.0));
        assert_eq!(t.value(a), Ok(800.0));

        // Changing the root propagates.
        let mut changed = t.get(w).unwrap().clone();
        changed.expression = "2 in".into();
        t.replace(changed).unwrap();
        t.evaluate(&EvalSettings::default());
        assert!((t.value(h).unwrap() - 25.4).abs() < 1e-12);
    }

    #[test]
    fn rejects_unknown_names_bad_syntax_and_reserved_names() {
        let mut ids = IdAllocator::default();
        let mut t = ParameterTable::default();
        let err = t
            .insert(user(&mut ids, "a", "b + 1", Unit::Millimeter))
            .unwrap_err();
        assert!(matches!(
            err,
            ParamError::Expression {
                error: ExprError::UnknownIdentifier(_),
                ..
            }
        ));
        assert!(
            t.insert(user(&mut ids, "a", "1 +", Unit::Millimeter))
                .is_err()
        );
        assert_eq!(
            t.insert(user(&mut ids, "mm", "1", Unit::Millimeter)),
            Err(ParamError::InvalidName("mm".into()))
        );
        assert_eq!(
            t.insert(user(&mut ids, "2x", "1", Unit::Millimeter)),
            Err(ParamError::InvalidName("2x".into()))
        );
        t.insert(user(&mut ids, "a", "1", Unit::Millimeter))
            .unwrap();
        assert_eq!(
            t.insert(user(&mut ids, "a", "1", Unit::Millimeter)),
            Err(ParamError::DuplicateName("a".into()))
        );
    }

    #[test]
    fn detects_direct_and_indirect_cycles() {
        let mut ids = IdAllocator::default();
        let mut t = ParameterTable::default();
        let a = user(&mut ids, "a", "1 mm", Unit::Millimeter);
        let b = user(&mut ids, "b", "a * 2", Unit::Millimeter);
        let c = user(&mut ids, "c", "b + 1", Unit::Millimeter);
        let a_id = a.id;
        t.insert(a).unwrap();
        t.insert(b).unwrap();
        t.insert(c).unwrap();

        let mut self_ref = t.get(a_id).unwrap().clone();
        self_ref.expression = "a + 1".into();
        assert!(matches!(t.replace(self_ref), Err(ParamError::Cycle(_))));

        let mut indirect = t.get(a_id).unwrap().clone();
        indirect.expression = "c - 1".into();
        match t.replace(indirect) {
            Err(ParamError::Cycle(path)) => assert_eq!(path, ["a", "c", "b", "a"]),
            other => panic!("expected cycle, got {other:?}"),
        }
        // The rejected edit left the table unchanged.
        assert_eq!(t.get(a_id).unwrap().expression, "1 mm");
        assert!(t.cycles().is_empty());
    }

    #[test]
    fn cycles_in_loaded_data_become_per_parameter_errors() {
        let mut ids = IdAllocator::default();
        let mut t = ParameterTable::default();
        // Bypass validation the way a corrupt file would.
        for (name, expression) in [("a", "b"), ("b", "a"), ("c", "a + 1"), ("d", "5")] {
            let p = user(&mut ids, name, expression, Unit::Millimeter);
            t.params.insert(p.id, p);
        }
        assert_eq!(t.cycles().len(), 1);
        t.evaluate(&EvalSettings::default());
        let a = t.by_name("a").unwrap().id;
        let c = t.by_name("c").unwrap().id;
        let d = t.by_name("d").unwrap().id;
        assert!(matches!(t.value(a), Err(ParamError::Cycle(_))));
        assert!(matches!(
            t.value(c),
            Err(ParamError::Expression {
                error: ExprError::Upstream(_),
                ..
            })
        ));
        assert_eq!(t.value(d), Ok(5.0));
    }

    #[test]
    fn remove_refuses_while_referenced_and_rename_rewrites_references() {
        let mut ids = IdAllocator::default();
        let mut t = ParameterTable::default();
        let a = user(&mut ids, "a", "3 mm", Unit::Millimeter);
        let b = user(&mut ids, "b", "a*2 + max(a, 1)", Unit::Millimeter);
        let (a_id, b_id) = (a.id, b.id);
        t.insert(a).unwrap();
        t.insert(b).unwrap();
        assert!(matches!(t.remove(a_id), Err(ParamError::InUse { .. })));

        // A bare rename that would orphan `b` is refused...
        let mut bare = t.get(a_id).unwrap().clone();
        bare.name = "len".into();
        assert!(matches!(t.replace(bare), Err(ParamError::InUse { .. })));

        // ...but the rename plan rewrites the references.
        let plan = t.rename_plan(a_id, "len").unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[1].expression, "len*2 + max(len, 1)");
        t.replace_all(plan).unwrap();
        assert_eq!(t.get(a_id).unwrap().name, "len");
        t.evaluate(&EvalSettings::default());
        assert_eq!(t.value(b_id), Ok(9.0));
        t.remove(b_id).unwrap();
        t.remove(a_id).unwrap();
        assert!(t.is_empty());
    }

    #[test]
    fn unitless_numbers_use_the_parameters_own_unit() {
        let mut ids = IdAllocator::default();
        let mut t = ParameterTable::default();
        let w = user(&mut ids, "w", "2", Unit::Inch);
        let a = user(&mut ids, "a", "0.5", Unit::Radian);
        let (w_id, a_id) = (w.id, a.id);
        t.insert(w).unwrap();
        t.insert(a).unwrap();
        t.evaluate(&EvalSettings::default());
        assert!((t.value(w_id).unwrap() - 50.8).abs() < 1e-12);
        assert_eq!(t.value(a_id), Ok(0.5));
    }

    #[test]
    fn model_names_skip_taken_names() {
        let mut ids = IdAllocator::default();
        let mut t = ParameterTable::default();
        t.insert(user(&mut ids, "d1", "1", Unit::Millimeter))
            .unwrap();
        assert_eq!(t.next_model_name(), "d2");
        assert_eq!(t.next_model_name(), "d3");
    }
}
