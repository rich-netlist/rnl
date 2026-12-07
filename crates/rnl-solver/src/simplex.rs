//! An incremental bounded simplex over exact rationals, after Dutertre and de Moura, "A Fast
//! Linear-Arithmetic Solver for DPLL(T)" (CAV 2006).
//!
//! The resolution of 8.5 takes the facts in one at a time and asks, after each, whether the facts
//! kept so far and the new one still have a solution together; a fact that does not fit is
//! discarded, with the facts it conflicts with. The coordinates are then the optimum of a series
//! of LPs over what was kept. Both work on one tableau:
//!
//! - **Variables**: the structural ones a caller makes ([`Simplex::new_var`]), such as an origin
//!   coordinate on one axis, and one slack variable per **row**, which names a linear form,
//!   `s = Σ aᵢ xᵢ` ([`Simplex::add_row`]). Rows are only ever added; the same form gives the same
//!   row, so a form that several facts bound, such as `x_B − x_A`, is one row.
//! - **Bounds**: each variable has an optional lower and upper bound, each with the tag of what
//!   asserted it: a unit of 8.5, a literal of the search. `x = v` is both bounds of `x`, and
//!   `x_B − x_A ≥ m` the lower bound of the row `x_B − x_A` ([`Simplex::assert`]). A bound no
//!   stronger than the one in place changes nothing, so the tag in place is the earlier one: the
//!   explanations lean towards what came first.
//! - **Check** ([`Simplex::check`]): brings every variable within its bounds by pivoting. It fixes
//!   the smallest basic variable out of its bounds, and moves the variable of its row whose pivot
//!   costs least: one with no bound in the way first, then the one in the fewest rows. Rows added
//!   after the rest, such as `t ≥ |xᵢ − xⱼ|` for the wire length of the coordinate LP, are then
//!   fixed by one pivot each on their own `t`, where the smallest variable would be an old one
//!   and each pivot would spread through the tableau. Once variables have left the basis again
//!   [`BLAND_AFTER`] times within one check, it takes Bland's rule (always the smallest variable
//!   that qualifies), which terminates. Either way the same input gives the same pivots. When a
//!   row cannot be brought within its bounds, because every variable of it that could help is at
//!   a bound, the bounds that hold it are the **explanation**: those bounds alone have no
//!   solution, a Farkas certificate read off the row.
//! - **Undo** ([`Simplex::checkpoint`], [`Simplex::backtrack`]): bounds are undone in the reverse
//!   order, and the rows stay, bounding nothing. Undoing only loosens bounds, so the assignment
//!   stays as valid as the tableau needs: no pivot is undone.
//! - **Optimum** ([`Simplex::minimize`]): the primal simplex from the current solution over the
//!   same tableau, for the layers of the lexicographic LP of the coordinates. The objective is a
//!   row like any form, so its reduced costs are read off that row, which the pivots keep up to
//!   date. Of the variables that lower the objective, it moves the one whose pivot costs least, as
//!   the check does; after [`BLAND_AFTER_DEGENERATE`] steps in a row that move nothing, it takes
//!   Bland's rule for the rest of the minimisation, which terminates.
//!
//! Every number is a [`Q`]: no decision compares floating point, and the result is the same on
//! every platform. The pivots are counted, and with a limit ([`Simplex::set_pivot_limit`])
//! [`Simplex::check`] and [`Simplex::minimize`] stop with [`Failure::Budget`] instead of going on,
//! the caps of the solver's own work (plan 5.9). The resolution of 8.5 is bounded by time instead
//! (the draft 0.3, 8.5): [`Simplex::check_until`] asks the caller every [`PIVOTS_PER_READ`] pivots
//! whether its time is out, and stops with [`Failure::Time`] when it is.

// Used by `resolve`; what only the coordinate LP uses (minimisation) waits for stage S3.
#![cfg_attr(not(test), allow(dead_code))]

use crate::budget::Cx;
use std::collections::{BTreeMap, BTreeSet};

use num_traits::{One, Zero};

use crate::rational::Q;

/// A variable of the tableau, by its index: structural and slack variables share the numbering,
/// which is also the order of Bland's rule and of the ties of [`Simplex::check`].
pub(crate) type Var = usize;

/// A linear form with a constant, `Σ aᵢ xᵢ + c`: the terms sorted by variable, none with a zero
/// coefficient.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LinExpr {
    terms: Vec<(Var, Q)>,
    constant: Q,
}

impl LinExpr {
    /// The constant `c`.
    pub(crate) fn constant(c: Q) -> LinExpr {
        LinExpr { terms: Vec::new(), constant: c }
    }

    /// The variable `v`.
    pub(crate) fn var(v: Var) -> LinExpr {
        LinExpr::term(v, Q::one())
    }

    /// `a v`.
    pub(crate) fn term(v: Var, a: Q) -> LinExpr {
        let mut e = LinExpr::default();
        e.add_term(v, &a);
        e
    }

    /// `to − from`, the difference of two variables.
    pub(crate) fn diff(to: Var, from: Var) -> LinExpr {
        let mut e = LinExpr::var(to);
        e.add_term(from, &-Q::one());
        e
    }

    /// The sum of the terms, in any order and with repeats, and a constant.
    pub(crate) fn from_terms(terms: impl IntoIterator<Item = (Var, Q)>, constant: Q) -> LinExpr {
        let mut raw: Vec<(Var, Q)> = terms.into_iter().filter(|(_, a)| !a.is_zero()).collect();
        raw.sort_by_key(|(v, _)| *v);
        let mut out: Vec<(Var, Q)> = Vec::with_capacity(raw.len());
        for (v, a) in raw {
            if let Some((last_v, last_a)) = out.last_mut() {
                if *last_v == v {
                    *last_a += a;
                    if last_a.is_zero() {
                        out.pop();
                    }
                    continue;
                }
            }
            out.push((v, a));
        }
        LinExpr { terms: out, constant }
    }

    /// Adds `a v`.
    pub(crate) fn add_term(&mut self, v: Var, a: &Q) {
        if a.is_zero() {
            return;
        }
        if self.terms.last().is_none_or(|(last, _)| *last < v) {
            self.terms.push((v, a.clone()));
            return;
        }
        match self.terms.binary_search_by_key(&v, |(u, _)| *u) {
            Ok(i) => {
                self.terms[i].1 += a;
                if self.terms[i].1.is_zero() {
                    self.terms.remove(i);
                }
            }
            Err(i) => {
                self.terms.insert(i, (v, a.clone()));
            }
        }
    }

    /// Adds `factor` times `other`, its constant included.
    pub(crate) fn add_scaled(&mut self, other: &LinExpr, factor: &Q) {
        axpy(&mut self.terms, &other.terms, factor);
        self.constant += &other.constant * factor;
    }

    /// Adds a constant.
    pub(crate) fn add_constant(&mut self, c: &Q) {
        self.constant += c;
    }

    /// The form times `factor`.
    pub(crate) fn scaled(&self, factor: &Q) -> LinExpr {
        let mut e = LinExpr::default();
        e.add_scaled(self, factor);
        e
    }

    /// The terms, sorted by variable, none zero.
    pub(crate) fn terms(&self) -> &[(Var, Q)] {
        &self.terms
    }

    /// The constant.
    pub(crate) fn constant_part(&self) -> &Q {
        &self.constant
    }

    /// Whether it has no variable.
    pub(crate) fn is_constant(&self) -> bool {
        self.terms.is_empty()
    }

    /// Its value with each variable given the value `value` gives it.
    pub(crate) fn eval(&self, mut value: impl FnMut(Var) -> Q) -> Q {
        let mut sum = self.constant.clone();
        for (v, a) in &self.terms {
            sum += a * value(*v);
        }
        sum
    }
}

/// How a form compares with a constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rel {
    /// `≤`
    Le,
    /// `≥`
    Ge,
    /// `=`
    Eq,
}

/// Why [`Simplex::check`] or [`Simplex::minimize`] gave no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure<T> {
    /// The bounds with these tags have no solution together: sorted, without repeats. The set
    /// is valid but not always minimal; the resolution of 8.5 makes it minimal (plan 5.3).
    Conflict(Vec<T>),
    /// The objective of [`Simplex::minimize`] has no lower bound.
    Unbounded,
    /// The limit on pivots was reached first ([`Simplex::set_pivot_limit`]).
    Budget,
    /// The caller's time ran out first ([`Simplex::check_until`]).
    Time,
}

#[derive(Clone, Debug)]
struct Bound<T> {
    value: Q,
    tag: T,
}

#[derive(Clone, Debug)]
struct VarState<T> {
    value: Q,
    lower: Option<Bound<T>>,
    upper: Option<Bound<T>>,
    /// The row whose basic variable it is.
    row: Option<usize>,
}

impl<T> VarState<T> {
    fn below(&self) -> bool {
        self.lower.as_ref().is_some_and(|l| self.value < l.value)
    }

    fn above(&self) -> bool {
        self.upper.as_ref().is_some_and(|u| self.value > u.value)
    }

    fn can_increase(&self) -> bool {
        self.upper.as_ref().is_none_or(|u| self.value < u.value)
    }

    fn can_decrease(&self) -> bool {
        self.lower.as_ref().is_none_or(|l| self.value > l.value)
    }
}

/// Terms of a tableau row in ascending variable order, none zero.
/// Small rows stay compact in a sorted `Vec`; dense rows (such as large objective rows) switch to
/// a `BTreeMap` so sparse updates run in O(|def| log |row|) without shifting or cloning the row.
#[derive(Clone, Debug)]
enum Terms {
    Small(Vec<(Var, Q)>),
    Large(BTreeMap<Var, Q>),
}

const LARGE_ROW_THRESHOLD: usize = 64;

impl Terms {
    fn from_sorted(v: Vec<(Var, Q)>) -> Self {
        if v.len() > LARGE_ROW_THRESHOLD {
            Self::Large(v.into_iter().collect())
        } else {
            Self::Small(v)
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Small(v) => v.len(),
            Self::Large(m) => m.len(),
        }
    }

    fn get(&self, v: Var) -> Option<&Q> {
        match self {
            Self::Small(terms) => coefficient(terms, v),
            Self::Large(map) => map.get(&v),
        }
    }

    fn remove(&mut self, v: Var) -> Option<Q> {
        match self {
            Self::Small(terms) => terms.binary_search_by_key(&v, |(w, _)| *w).ok().map(|i| terms.remove(i).1),
            Self::Large(map) => map.remove(&v),
        }
    }

    fn for_each(&self, mut f: impl FnMut(Var, &Q)) {
        match self {
            Self::Small(terms) => {
                for (v, q) in terms {
                    f(*v, q);
                }
            }
            Self::Large(map) => {
                for (v, q) in map {
                    f(*v, q);
                }
            }
        }
    }

    fn first_matching(&self, mut pred: impl FnMut(Var, &Q) -> bool) -> Option<(Var, bool)> {
        match self {
            Self::Small(terms) => terms.iter().find(|(v, d)| pred(*v, d)).map(|(v, d)| (*v, d.is_negative())),
            Self::Large(map) => map.iter().find(|(v, d)| pred(**v, d)).map(|(v, d)| (*v, d.is_negative())),
        }
    }

    fn vars(&self) -> Vec<Var> {
        match self {
            Self::Small(terms) => terms.iter().map(|(v, _)| *v).collect(),
            Self::Large(map) => map.keys().copied().collect(),
        }
    }

    /// `self += a * x`, updating `cols[v]` for row `r` only where a variable enters or leaves
    /// this row. A small row is merged into `spare`, which then holds the row's old buffer, empty,
    /// for the next row: the rows a pivot rewrites share two buffers instead of one each.
    fn axpy_with_cols(
        &mut self,
        x: &[(Var, Q)],
        a: &Q,
        cols: &mut [BTreeSet<usize>],
        r: usize,
        spare: &mut Vec<(Var, Q)>,
    ) {
        if a.is_zero() || x.is_empty() {
            return;
        }
        match self {
            Self::Small(row) => {
                let mut acc = std::mem::take(spare);
                acc.clear();
                acc.reserve(row.len() + x.len());
                let mut old = row.drain(..).peekable();
                let mut x = x.iter().peekable();
                loop {
                    match (old.peek(), x.peek()) {
                        (Some((u, _)), Some((v, _))) if u < v => acc.extend(old.next()),
                        (Some((u, _)), Some((v, _))) if u == v => {
                            let (u, c) = old.next().expect("peeked");
                            let (_, d) = x.next().expect("peeked");
                            let sum = c + a * d;
                            if sum.is_zero() {
                                cols[u].remove(&r);
                            } else {
                                acc.push((u, sum));
                            }
                        }
                        (_, Some(_)) => {
                            let (v, d) = x.next().expect("peeked");
                            cols[*v].insert(r);
                            acc.push((*v, a * d));
                        }
                        (Some(_), None) => acc.extend(old.next()),
                        (None, None) => break,
                    }
                }
                drop(old);
                *spare = std::mem::replace(row, acc);
                if row.len() > LARGE_ROW_THRESHOLD {
                    let map: BTreeMap<Var, Q> = std::mem::take(row).into_iter().collect();
                    *self = Self::Large(map);
                }
            }
            Self::Large(map) => {
                for (v, d) in x {
                    let delta = a * d;
                    match map.entry(*v) {
                        std::collections::btree_map::Entry::Occupied(mut e) => {
                            *e.get_mut() += delta;
                            if e.get().is_zero() {
                                e.remove();
                                cols[*v].remove(&r);
                            }
                        }
                        std::collections::btree_map::Entry::Vacant(e) => {
                            e.insert(delta);
                            cols[*v].insert(r);
                        }
                    }
                }
            }
        }
    }
}

/// A row of the tableau: `basic = Σ aⱼ xⱼ` over nonbasic variables, sorted, none zero.
#[derive(Clone, Debug)]
struct Row {
    basic: Var,
    terms: Terms,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Lower,
    Upper,
}

/// A bound replaced, to put back on undo.
#[derive(Clone, Debug)]
struct Undo<T> {
    var: Var,
    side: Side,
    old: Option<Bound<T>>,
}

/// The tableau, the bounds with their tags, and the undo stack.
#[derive(Clone, Debug)]
pub(crate) struct Simplex<T> {
    vars: Vec<VarState<T>>,
    rows: Vec<Row>,
    /// The slack variable of each form a row was made for, so one form makes one row.
    forms: BTreeMap<Vec<(Var, Q)>, Var>,
    trail: Vec<Undo<T>>,
    /// The rows each nonbasic variable occurs in: `cols[v].len()` is what a pivot on `v` costs
    /// and avoids scanning the whole tableau on updates, ratio tests and pivots.
    cols: Vec<BTreeSet<usize>>,
    /// Basic variables currently outside their bounds, in variable order for Bland's rule.
    violated: BTreeSet<Var>,
    /// Variables whose values changed since the last [`Self::drain_dirty`].
    dirty: Vec<Var>,
    dirty_mark: Vec<bool>,
    /// Total nonzero terms currently stored across all rows of the tableau.
    total_terms: usize,
    pivots: u64,
    pivot_limit: Option<u64>,
    /// [`Simplex::check`] chooses by Bland's rule once variables have left the basis again this
    /// many times within one check ([`BLAND_AFTER`]).
    bland_after: u64,
    /// A buffer that the rows a pivot rewrites are merged into in turn ([`Terms::axpy_with_cols`]).
    spare: Vec<(Var, Q)>,
}

/// How many times variables may leave the basis again within one [`Simplex::check`] before it
/// chooses by Bland's rule. Every pivot makes one variable leave the basis, so a check that has
/// not finished after this many pivots more than there are variables chooses by Bland's rule,
/// which terminates.
pub(crate) const BLAND_AFTER: u64 = 1000;

/// How many steps in a row of one [`Simplex::minimize`] may move no variable (a step of length 0,
/// which only changes the basis) before it chooses by Bland's rule for the rest of that
/// minimisation. The simplex can only cycle through such steps, and Bland's rule terminates.
pub(crate) const BLAND_AFTER_DEGENERATE: u64 = 64;

/// How many pivots of one [`Simplex::check_until`] pass between two questions to the caller
/// whether its time is out: a pivot over exact rationals costs far more than reading a clock, so
/// the question costs little, and a check that runs long is stopped within a few pivots.
pub(crate) const PIVOTS_PER_READ: u64 = 16;

impl<T: Clone + Ord> Default for Simplex<T> {
    fn default() -> Self {
        Simplex::new()
    }
}

impl<T: Clone + Ord> Simplex<T> {
    pub(crate) fn new() -> Simplex<T> {
        Simplex {
            vars: Vec::new(),
            rows: Vec::new(),
            forms: BTreeMap::new(),
            trail: Vec::new(),
            cols: Vec::new(),
            violated: BTreeSet::new(),
            dirty: Vec::new(),
            dirty_mark: Vec::new(),
            total_terms: 0,
            pivots: 0,
            pivot_limit: None,
            bland_after: BLAND_AFTER,
            spare: Vec::new(),
        }
    }

    /// A new structural variable, with no bound and the value 0.
    pub(crate) fn new_var(&mut self) -> Var {
        self.vars.push(VarState { value: Q::zero(), lower: None, upper: None, row: None });
        self.cols.push(BTreeSet::new());
        self.dirty_mark.push(false);
        self.vars.len() - 1
    }

    /// Marks `v` as having a value that callers caching geometry should refresh.
    pub(crate) fn mark_dirty(&mut self, v: Var) {
        if let Some(slot) = self.dirty_mark.get_mut(v) {
            if !*slot {
                *slot = true;
                self.dirty.push(v);
            }
        }
    }

    /// Returns all variables whose values changed since the last drain.
    pub(crate) fn drain_dirty(&mut self) -> Vec<Var> {
        let out = std::mem::take(&mut self.dirty);
        for &v in &out {
            self.dirty_mark[v] = false;
        }
        out
    }

    fn sync_violated(&mut self, v: Var) {
        let s = &self.vars[v];
        if s.row.is_some() && (s.below() || s.above()) {
            self.violated.insert(v);
        } else {
            self.violated.remove(&v);
        }
    }

    /// How many variables there are, structural and slack.
    pub(crate) fn var_count(&self) -> usize {
        self.vars.len()
    }

    /// How many rows there are.
    pub(crate) fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// How many pivots have been made, a move of a nonbasic variable from one bound to the other
    /// in [`Simplex::minimize`] counting as one.
    pub(crate) fn pivots(&self) -> u64 {
        self.pivots
    }

    /// Stop [`Simplex::check`] and [`Simplex::minimize`] once the count of pivots reaches
    /// `limit`; none for no limit.
    pub(crate) fn set_pivot_limit(&mut self, limit: Option<u64>) {
        self.pivot_limit = limit;
    }

    /// Let [`Simplex::check`] choose by Bland's rule once variables have left the basis again
    /// `repeats` times within one check; 0 for Bland's rule throughout. For tests.
    #[cfg(test)]
    pub(crate) fn set_bland_after(&mut self, repeats: u64) {
        self.bland_after = repeats;
    }

    /// The current value of a variable: after a successful [`Simplex::check`], a solution of
    /// all the bounds.
    pub(crate) fn value(&self, v: Var) -> &Q {
        &self.vars[v].value
    }

    /// Neither basic nor referenced by any tableau row. Moving this coordinate
    /// cannot change another variable, including through an unbounded row.
    pub(crate) fn is_isolated(&self, v: Var) -> bool {
        self.vars[v].row.is_none() && self.cols[v].is_empty()
    }

    /// The value of a form under the current values.
    pub(crate) fn eval(&self, e: &LinExpr) -> Q {
        e.eval(|v| self.vars[v].value.clone())
    }

    /// The lower bound of a variable, with its tag.
    pub(crate) fn lower(&self, v: Var) -> Option<(&Q, &T)> {
        self.vars[v].lower.as_ref().map(|b| (&b.value, &b.tag))
    }

    /// The upper bound of a variable, with its tag.
    pub(crate) fn upper(&self, v: Var) -> Option<(&Q, &T)> {
        self.vars[v].upper.as_ref().map(|b| (&b.value, &b.tag))
    }

    /// The variable equal to the form's terms, its constant left out: the variable itself for a
    /// single term with coefficient 1, otherwise the slack variable of a row, made the first
    /// time the form is seen.
    #[cfg(test)]
    pub(crate) fn add_row(&mut self, cx: Cx<'_>, e: &LinExpr) -> Var {
        match self.add_row_inner(cx, e, false) {
            Ok(v) => v,
            Err(_) => unreachable!("unchecked row addition"),
        }
    }

    /// Like [`Self::add_row`], charging the tableau growth of a new row to the shared work budget.
    fn try_add_row(&mut self, cx: Cx<'_>, e: &LinExpr) -> Result<Var, Failure<T>> {
        self.add_row_inner(cx, e, true)
    }

    fn add_row_inner(&mut self, cx: Cx<'_>, e: &LinExpr, metered: bool) -> Result<Var, Failure<T>> {
        let terms = &e.terms;
        if let [(v, a)] = terms.as_slice() {
            if a.is_one() {
                return Ok(*v);
            }
        }
        if let Some(&s) = self.forms.get(terms) {
            return Ok(s);
        }
        if metered {
            let growth: u64 = terms
                .iter()
                .map(|(v, _)| self.vars[*v].row.map_or(1u64, |r| self.rows[r].terms.len().max(1) as u64))
                .fold(0u64, u64::saturating_add);
            if !cx.permit_size(crate::budget::Step::Pivot, growth.max(1)) {
                return Err(Failure::Budget);
            }
        }
        // the row over the nonbasic variables: the basic ones replaced by their rows
        let row: Vec<(Var, Q)> = if terms.len() <= 8 {
            let mut row: Vec<(Var, Q)> = Vec::new();
            for (v, a) in terms {
                match self.vars[*v].row {
                    Some(r) => match &self.rows[r].terms {
                        Terms::Small(ts) => axpy(&mut row, ts, a),
                        Terms::Large(map) => {
                            let ts: Vec<(Var, Q)> = map.iter().map(|(&u, q)| (u, q.clone())).collect();
                            axpy(&mut row, &ts, a);
                        }
                    },
                    None => axpy(&mut row, &[(*v, Q::one())], a),
                }
            }
            row
        } else {
            let mut acc: BTreeMap<Var, Q> = BTreeMap::new();
            let mut add = |u: Var, delta: Q| {
                if delta.is_zero() {
                    return;
                }
                match acc.entry(u) {
                    std::collections::btree_map::Entry::Occupied(mut e) => {
                        *e.get_mut() += delta;
                        if e.get().is_zero() {
                            e.remove();
                        }
                    }
                    std::collections::btree_map::Entry::Vacant(e) => {
                        e.insert(delta);
                    }
                }
            };
            for (v, a) in terms {
                match self.vars[*v].row {
                    Some(r) => match &self.rows[r].terms {
                        Terms::Small(ts) => {
                            for (u, c) in ts {
                                add(*u, a * c);
                            }
                        }
                        Terms::Large(map) => {
                            for (&u, c) in map {
                                add(u, a * c);
                            }
                        }
                    },
                    None => add(*v, a.clone()),
                }
            }
            acc.into_iter().collect()
        };
        let value = row.iter().fold(Q::zero(), |sum, (v, a)| sum + a * &self.vars[*v].value);
        let s = self.vars.len();
        let r = self.rows.len();
        self.vars.push(VarState { value, lower: None, upper: None, row: Some(r) });
        self.cols.push(BTreeSet::new());
        self.dirty_mark.push(false);
        update_cols_slice(&mut self.cols, r, &row, true);
        self.total_terms += row.len();
        self.rows.push(Row { basic: s, terms: Terms::from_sorted(row) });
        self.forms.insert(terms.clone(), s);
        Ok(s)
    }

    /// Asserts `e rel c` with the tag `tag`: a bound on the form's variable. The form is first
    /// divided by its first coefficient, so that forms that differ by a factor share one row.
    /// A form without variables is a constant, and holds or conflicts alone.
    ///
    /// A conflict with the opposite bound in place is found at once and changes nothing; other
    /// conflicts are found by [`Simplex::check`].
    pub(crate) fn assert(&mut self, cx: Cx<'_>, e: &LinExpr, rel: Rel, c: &Q, tag: T) -> Result<(), Failure<T>> {
        let rhs = c - &e.constant;
        let Some((_, lead)) = e.terms.first() else {
            let holds = match rel {
                Rel::Le => rhs >= Q::zero(),
                Rel::Ge => rhs <= Q::zero(),
                Rel::Eq => rhs.is_zero(),
            };
            return if holds { Ok(()) } else { Err(Failure::Conflict(vec![tag])) };
        };
        let lead = lead.clone();
        let form = LinExpr { terms: e.terms.iter().map(|(v, a)| (*v, a / &lead)).collect(), constant: Q::zero() };
        let bound = rhs / &lead;
        let rel = match rel {
            Rel::Le if lead.is_negative() => Rel::Ge,
            Rel::Ge if lead.is_negative() => Rel::Le,
            r => r,
        };
        let v = self.try_add_row(cx, &form)?;
        match rel {
            Rel::Le => self.assert_bounds(v, None, Some(bound), tag),
            Rel::Ge => self.assert_bounds(v, Some(bound), None, tag),
            Rel::Eq => self.assert_bounds(v, Some(bound.clone()), Some(bound), tag),
        }
    }

    /// Asserts `lower ≤ v ≤ upper`, either side optional, with one tag. When either side
    /// conflicts with a bound in place, nothing changes.
    pub(crate) fn assert_bounds(
        &mut self,
        v: Var,
        lower: Option<Q>,
        upper: Option<Q>,
        tag: T,
    ) -> Result<(), Failure<T>> {
        let s = &self.vars[v];
        if let (Some(l), Some(u)) = (&lower, &upper) {
            if l > u {
                return Err(Failure::Conflict(vec![tag]));
            }
        }
        if let (Some(l), Some(u)) = (&lower, &s.upper) {
            if *l > u.value {
                return Err(Failure::Conflict(sorted(vec![u.tag.clone(), tag])));
            }
        }
        if let (Some(u), Some(l)) = (&upper, &s.lower) {
            if *u < l.value {
                return Err(Failure::Conflict(sorted(vec![l.tag.clone(), tag])));
            }
        }
        if let Some(l) = lower {
            if self.vars[v].lower.as_ref().is_none_or(|old| l > old.value) {
                let old = self.vars[v].lower.replace(Bound { value: l.clone(), tag: tag.clone() });
                self.trail.push(Undo { var: v, side: Side::Lower, old });
                if self.vars[v].row.is_none() {
                    if self.vars[v].value < l {
                        self.update(v, l);
                    }
                } else {
                    self.sync_violated(v);
                }
            }
        }
        if let Some(u) = upper {
            if self.vars[v].upper.as_ref().is_none_or(|old| u < old.value) {
                let old = self.vars[v].upper.replace(Bound { value: u.clone(), tag });
                self.trail.push(Undo { var: v, side: Side::Upper, old });
                if self.vars[v].row.is_none() {
                    if self.vars[v].value > u {
                        self.update(v, u);
                    }
                } else {
                    self.sync_violated(v);
                }
            }
        }
        Ok(())
    }

    /// A point to come back to with [`Simplex::backtrack`].
    pub(crate) fn checkpoint(&self) -> usize {
        self.trail.len()
    }

    /// Undoes the bounds asserted since `checkpoint`. The rows made since stay.
    pub(crate) fn backtrack(&mut self, checkpoint: usize) {
        while self.trail.len() > checkpoint {
            let Some(u) = self.trail.pop() else { break };
            let s = &mut self.vars[u.var];
            match u.side {
                Side::Lower => s.lower = u.old,
                Side::Upper => s.upper = u.old,
            }
            if s.row.is_some() {
                self.sync_violated(u.var);
            }
        }
    }

    /// Brings every variable within its bounds, or explains why it cannot (see the module).
    pub(crate) fn check(&mut self, cx: Cx<'_>) -> Result<(), Failure<T>> {
        self.check_until(cx, &|| false)
    }

    /// [`Simplex::check`], asking `out_of_time` after every [`PIVOTS_PER_READ`] pivots of this
    /// check whether to stop, and stopping with [`Failure::Time`] when it says so: the time limit
    /// of the resolution of 8.5 (the draft 0.3, 8.5). A check stopped leaves a valid tableau, its
    /// variables not all within their bounds; a later check goes on from there.
    pub(crate) fn check_until(&mut self, cx: Cx<'_>, out_of_time: &dyn Fn() -> bool) -> Result<(), Failure<T>> {
        crate::profile::add(cx, "simplex_checks", 1);
        if self.violated.is_empty() {
            return Ok(());
        }
        self.profile_tableau_light(cx);
        crate::profile::checkpoint(cx);
        // the variables that have left the basis in this check, and how many times one left again
        let mut left: BTreeSet<Var> = BTreeSet::new();
        let mut repeats: u64 = 0;
        let mut made: u64 = 0;
        loop {
            // the smallest basic variable out of its bounds
            let Some(&xi) = self.violated.first() else { return Ok(()) };
            let below = self.vars[xi].below();
            let r = self.vars[xi].row.expect("a basic variable has a row");
            let Some(xj) = self.entering(r, below, repeats >= self.bland_after) else {
                return Err(Failure::Conflict(self.explain(r, below)));
            };
            if self.out_of_budget(cx, self.pivot_cost(self.rows[r].terms.len(), xj, Some(r))) {
                return Err(Failure::Budget);
            }
            if made > 0 && made.is_multiple_of(PIVOTS_PER_READ) && out_of_time() {
                return Err(Failure::Time);
            }
            let s = &self.vars[xi];
            let target = if below { &s.lower } else { &s.upper };
            let target = target.as_ref().expect("the violated bound").value.clone();
            self.pivot_and_update(cx, xi, xj, target, None);
            made += 1;
            if !left.insert(xi) {
                repeats += 1;
            }
        }
    }

    /// The nonbasic variable of row `r` that [`Simplex::check`] moves to bring the row's basic
    /// variable up to its lower bound (`below`) or down to its upper bound: one that can move the
    /// way that needs. By Bland's rule, the smallest. Otherwise the one whose pivot costs least:
    /// one without a bound on the side it moves towards first, since it cannot overshoot when it
    /// becomes basic, then the one in the fewest rows, since the pivot rewrites each of them, then
    /// the smallest. A variable made after the rest and bounding one row, such as the `t` of
    /// `t ≥ |xᵢ − xⱼ|`, so fixes its row in one pivot. None when no variable can move: the row
    /// explains the conflict.
    fn entering(&self, r: usize, below: bool, bland: bool) -> Option<Var> {
        let mut best: Option<((bool, usize), Var)> = None;
        let mut found_bland = None;
        self.rows[r].terms.for_each(|xj, a| {
            if found_bland.is_some() {
                return;
            }
            let s = &self.vars[xj];
            let (can_move, bounded) = if below == a.is_positive() {
                (s.can_increase(), s.upper.is_some())
            } else {
                (s.can_decrease(), s.lower.is_some())
            };
            if !can_move {
                return;
            }
            if bland {
                found_bland = Some(xj);
                return;
            }
            // the terms are sorted, so of equal keys the first is the smallest variable
            let key = (bounded, self.cols[xj].len());
            if best.as_ref().is_none_or(|(k, _)| key < *k) {
                best = Some((key, xj));
            }
        });
        found_bland.or_else(|| best.map(|(_, v)| v))
    }

    /// Minimises a form over the bounds, from the current solution: its optimum, the variables
    /// left at an optimal solution. [`Simplex::check`] runs first.
    ///
    /// The form, divided by its first coefficient as [`Simplex::assert`] divides it, is a row,
    /// made the first time and kept as rows are: its row over the nonbasic variables gives the
    /// reduced costs, and the pivots keep it up to date. A layer of the lexicographic LP that
    /// bounds the form by its optimum then bounds that same row.
    pub(crate) fn minimize(&mut self, cx: Cx<'_>, objective: &LinExpr) -> Result<Q, Failure<T>> {
        crate::profile::add(cx, "simplex_minimizations", 1);
        self.check(cx)?;
        let Some((_, lead)) = objective.terms.first() else { return Ok(objective.constant.clone()) };
        let lead = lead.clone();
        let form =
            LinExpr { terms: objective.terms.iter().map(|(v, a)| (*v, a / &lead)).collect(), constant: Q::zero() };
        // the objective is `lead · s` and a constant
        let s = self.try_add_row(cx, &form)?;
        self.profile_tableau_light(cx);
        let flip = lead.is_negative();
        // For large objective rows, track improving nonbasic variables incrementally so Bland
        // selection stays O(1) instead of rescanning thousands of terms on every pivot.
        let mut tracked_row: Option<usize> = None;
        let mut improving: BTreeSet<Var> = BTreeSet::new();
        let mut touched: Vec<Var> = Vec::new();
        // the steps in a row that moved nothing
        let mut degenerate: u64 = 0;
        loop {
            let lowers = |vars: &[VarState<T>], v: Var, d: &Q| {
                let x = &vars[v];
                let negative = d.is_negative() != flip;
                (negative && x.can_increase()) || (!negative && x.can_decrease())
            };
            let bland = degenerate >= BLAND_AFTER_DEGENERATE;
            // the terms of the objective's row read to choose the variable that enters
            let mut read = 0;
            let entering = match self.vars[s].row {
                Some(r) if !bland => {
                    let row = &self.rows[r].terms;
                    if row.len() > LARGE_ROW_THRESHOLD {
                        if tracked_row != Some(r) {
                            improving.clear();
                            let vars = &self.vars;
                            row.for_each(|v, d| {
                                if lowers(vars, v, d) {
                                    improving.insert(v);
                                }
                            });
                            tracked_row = Some(r);
                            read += row.len();
                        }
                        read += improving.len();
                        self.cheapest(improving.iter().map(|&v| (v, row.get(v).expect("in objective row"))), flip)
                    } else {
                        tracked_row = None;
                        read += row.len();
                        let vars = &self.vars;
                        let mut lowering = Vec::new();
                        row.for_each(|v, d| {
                            if lowers(vars, v, d) {
                                lowering.push((v, d.is_negative()));
                            }
                        });
                        self.cheapest_signed(lowering, flip)
                    }
                }
                Some(r) => {
                    if self.rows[r].terms.len() > LARGE_ROW_THRESHOLD {
                        if tracked_row != Some(r) {
                            improving.clear();
                            let vars = &self.vars;
                            self.rows[r].terms.for_each(|v, d| {
                                if lowers(vars, v, d) {
                                    improving.insert(v);
                                }
                            });
                            tracked_row = Some(r);
                        }
                        improving
                            .first()
                            .copied()
                            .map(|v| (v, self.rows[r].terms.get(v).expect("in objective row").is_negative()))
                    } else {
                        tracked_row = None;
                        let vars = &self.vars;
                        self.rows[r].terms.first_matching(|v, d| lowers(vars, v, d))
                    }
                }
                None => {
                    tracked_row = None;
                    lowers(&self.vars, s, &Q::one()).then_some((s, false))
                }
            };
            let Some((xk, negative)) = entering else { return Ok(self.eval(objective)) };
            let increase = negative != flip;
            // the ratio test: how far it can move before a variable reaches a bound; of equal
            // steps, the smallest variable (Bland), itself included
            let x = &self.vars[xk];
            let mut step: Option<(Q, Var)> = if increase {
                x.upper.as_ref().map(|u| (&u.value - &x.value, xk))
            } else {
                x.lower.as_ref().map(|l| (&x.value - &l.value, xk))
            };
            for &r in &self.cols[xk] {
                let row = &self.rows[r];
                let Some(a) = row.terms.get(xk) else { continue };
                let rate = if increase { a.clone() } else { -a };
                let b = &self.vars[row.basic];
                let limit = if rate.is_positive() {
                    b.upper.as_ref().map(|u| (&u.value - &b.value) / &rate)
                } else {
                    b.lower.as_ref().map(|l| (&l.value - &b.value) / &rate)
                };
                if let Some(t) = limit {
                    if step.as_ref().is_none_or(|(best, var)| t < *best || (t == *best && row.basic < *var)) {
                        step = Some((t, row.basic));
                    }
                }
            }
            let Some((theta, xl)) = step else { return Err(Failure::Unbounded) };
            if theta.is_zero() {
                degenerate += 1;
            } else if !bland {
                degenerate = 0;
            }
            let exchange = (xl != xk).then(|| self.vars[xl].row.expect("basic"));
            if self.out_of_budget(cx, self.pivot_cost(self.cols[xk].len().saturating_add(read), xk, exchange)) {
                return Err(Failure::Budget);
            }
            if xl == xk {
                let value = &self.vars[xk].value;
                let target = if increase { value + &theta } else { value - &theta };
                self.update(xk, target);
                if let Some(r) = tracked_row {
                    if self.rows[r].terms.get(xk).is_some_and(|d| lowers(&self.vars, xk, d)) {
                        improving.insert(xk);
                    } else {
                        improving.remove(&xk);
                    }
                }
                self.pivots += 1;
                crate::profile::add(cx, "pivots", 1);
                if self.pivots.is_multiple_of(PIVOTS_PER_READ) {
                    crate::profile::checkpoint(cx);
                }
            } else {
                let rate = self.rows[self.vars[xl].row.expect("basic")].terms.get(xk).expect("in the row");
                let up = rate.is_positive() == increase;
                let b = &self.vars[xl];
                let target = if up { &b.upper } else { &b.lower };
                let target = target.as_ref().expect("the bound reached").value.clone();
                touched.clear();
                let watch = tracked_row.filter(|_| xl != s).map(|r| (r, &mut touched));
                self.pivot_and_update(cx, xl, xk, target, watch);
                if let Some(r) = tracked_row {
                    if self.vars[s].row == Some(r) {
                        improving.remove(&xk);
                        for &v in &touched {
                            if self.rows[r].terms.get(v).is_some_and(|d| lowers(&self.vars, v, d)) {
                                improving.insert(v);
                            } else {
                                improving.remove(&v);
                            }
                        }
                    } else {
                        tracked_row = None;
                    }
                }
            }
        }
    }

    /// Keeps the optimum that [`Simplex::minimize`] just found for `objective`, for the next
    /// layer of a lexicographic LP, without adding a row: every nonbasic variable of the
    /// objective's row is fixed at its value, with the tag `tag`. At an optimum those are the
    /// variables with a reduced cost other than 0, each at the bound that blocks it, so the
    /// solutions left are exactly the optimal ones: the objective is its optimum plus the sum of
    /// those variables' moves times their reduced costs, each move a cost. A bound `objective ≤
    /// optimum` would say the same with a row over all its variables, which every later pivot
    /// would have to rewrite.
    pub(crate) fn keep_optimum(&mut self, cx: Cx<'_>, objective: &LinExpr, tag: T) -> Result<(), Failure<T>> {
        let Some((_, lead)) = objective.terms.first() else { return Ok(()) };
        let lead = lead.clone();
        let form =
            LinExpr { terms: objective.terms.iter().map(|(v, a)| (*v, a / &lead)).collect(), constant: Q::zero() };
        let s = self.try_add_row(cx, &form)?;
        let fixed: Vec<Var> = match self.vars[s].row {
            Some(r) => self.rows[r].terms.vars(),
            None => vec![s],
        };
        for v in fixed {
            let value = self.vars[v].value.clone();
            self.assert_bounds(v, Some(value.clone()), Some(value), tag.clone())?;
        }
        Ok(())
    }

    /// Of the variables `candidates` that lower the objective, each with its reduced cost, the one
    /// [`Simplex::minimize`] moves: the one whose pivot costs least, by the order of
    /// [`Simplex::entering`] (no bound on the side it moves towards first, then the fewest rows,
    /// then the smallest), with whether its reduced cost is negative.
    fn cheapest<'q>(&self, candidates: impl Iterator<Item = (Var, &'q Q)>, flip: bool) -> Option<(Var, bool)> {
        self.cheapest_signed(candidates.map(|(v, d)| (v, d.is_negative())), flip)
    }

    /// [`Simplex::cheapest`], each candidate with whether its reduced cost is negative.
    fn cheapest_signed(&self, candidates: impl IntoIterator<Item = (Var, bool)>, flip: bool) -> Option<(Var, bool)> {
        let mut best: Option<((bool, usize), (Var, bool))> = None;
        for (v, negative) in candidates {
            let x = &self.vars[v];
            let bounded = if negative != flip { x.upper.is_some() } else { x.lower.is_some() };
            let key = (bounded, self.cols[v].len());
            // the candidates come in variable order, so of equal keys the first is the smallest
            if best.as_ref().is_none_or(|(k, _)| key < *k) {
                best = Some((key, (v, negative)));
            }
        }
        best.map(|(_, chosen)| chosen)
    }

    fn out_of_budget(&self, cx: Cx<'_>, cost: u64) -> bool {
        self.pivot_limit.is_some_and(|limit| self.pivots >= limit) || !cx.permit_size(crate::budget::Step::Pivot, cost)
    }

    /// The work of the next step of [`Simplex::check`] or [`Simplex::minimize`]: the elements it
    /// touches. `scanned` is what it reads to choose the step, the terms of the row whose
    /// variable [`Simplex::check`] brings within its bounds, or, for [`Simplex::minimize`], the
    /// terms of the objective's row it chooses the entering variable from (for a long row, the
    /// set of those that lower it, kept as pivots change the row) and the rows of that variable
    /// that its ratio test reads. When the variable `xj` enters the basis in row `r`, the step
    /// writes the row made from `r` into each row that `xj` occurs in, and the values of their
    /// basic variables with it; when it only moves `xj` to a bound (`r` none), the values of the
    /// basic variables of those rows. Not the size of the tableau: the basic variable out of its
    /// bounds is the first of a set kept as bounds change, and a step touches the rows of one
    /// variable. Not the search by Bland's rule, which stops at the first variable that lowers
    /// the objective.
    fn pivot_cost(&self, scanned: usize, xj: Var, r: Option<usize>) -> u64 {
        let written = match r {
            Some(r) => crate::budget::product(self.cols[xj].len(), self.rows[r].terms.len().saturating_add(1)),
            None => self.cols[xj].len() as u64,
        };
        (scanned as u64).saturating_add(written)
    }

    /// The tags of the bounds that keep the basic variable of row `r` out of its bounds: its own
    /// violated bound, and the bounds each nonbasic variable of the row is held at.
    fn explain(&self, r: usize, below: bool) -> Vec<T> {
        let row = &self.rows[r];
        let s = &self.vars[row.basic];
        let own = if below { &s.lower } else { &s.upper };
        let mut tags = vec![own.as_ref().expect("the violated bound").tag.clone()];
        row.terms.for_each(|xj, a| {
            let s = &self.vars[xj];
            // below: the row is at its largest, each term at the bound that makes it so
            let at_upper = a.is_positive() == below;
            let bound = if at_upper { &s.upper } else { &s.lower };
            tags.push(bound.as_ref().expect("a variable that cannot move is at a bound").tag.clone());
        });
        sorted(tags)
    }

    /// Sets a nonbasic variable to `value`, and the basic variables with it.
    fn update(&mut self, v: Var, value: Q) {
        let delta = &value - &self.vars[v].value;
        self.vars[v].value = value;
        if let Some(slot) = self.dirty_mark.get_mut(v) {
            if !*slot {
                *slot = true;
                self.dirty.push(v);
            }
        }
        for &r in &self.cols[v] {
            let row = &self.rows[r];
            if let Some(a) = row.terms.get(v) {
                let basic = row.basic;
                self.vars[basic].value += a * &delta;
                let s = &self.vars[basic];
                if s.below() || s.above() {
                    self.violated.insert(basic);
                } else {
                    self.violated.remove(&basic);
                }
                if let Some(slot) = self.dirty_mark.get_mut(basic) {
                    if !*slot {
                        *slot = true;
                        self.dirty.push(basic);
                    }
                }
            }
        }
    }

    /// Gives the basic variable `xi` the value `value` by moving the nonbasic `xj`, then
    /// exchanges them: `xj` becomes basic in `xi`'s row.
    fn pivot_and_update(&mut self, cx: Cx<'_>, xi: Var, xj: Var, value: Q, watch: Option<(usize, &mut Vec<Var>)>) {
        let r = self.vars[xi].row.expect("basic");
        let a = self.rows[r].terms.get(xj).expect("in the row").clone();
        let theta = (&value - &self.vars[xi].value) / &a;
        self.vars[xi].value = value;
        self.vars[xj].value += &theta;
        self.mark_dirty(xi);
        self.mark_dirty(xj);
        let affected: Vec<usize> = self.cols[xj].iter().copied().filter(|&k| k != r).collect();
        for &k in &affected {
            let basic = self.rows[k].basic;
            if let Some(c) = self.rows[k].terms.get(xj) {
                self.vars[basic].value += c * &theta;
                self.sync_violated(basic);
                self.mark_dirty(basic);
            }
        }
        // xi = a xj + Σ c x  becomes  xj = xi / a − Σ (c / a) x
        let inv = a.recip();
        let mut def: Vec<(Var, Q)> = Vec::with_capacity(self.rows[r].terms.len());
        self.rows[r].terms.for_each(|v, c| {
            if v != xj {
                def.push((v, -(c * &inv)));
            }
        });
        let at = def.partition_point(|(v, _)| *v < xi);
        def.insert(at, (xi, inv));
        let mut watch = watch;
        for &k in &affected {
            let row = &mut self.rows[k];
            if let Some(c) = row.terms.remove(xj) {
                self.cols[xj].remove(&k);
                self.total_terms -= row.terms.len() + 1;
                row.terms.axpy_with_cols(&def, &c, &mut self.cols, k, &mut self.spare);
                self.total_terms += row.terms.len();
                if let Some((wr, out)) = watch.as_mut() {
                    if *wr == k {
                        out.extend(def.iter().map(|(v, _)| *v));
                    }
                }
            }
        }
        update_cols_terms(&mut self.cols, r, &self.rows[r].terms, false);
        self.total_terms -= self.rows[r].terms.len();
        update_cols_slice(&mut self.cols, r, &def, true);
        self.total_terms += def.len();
        self.rows[r] = Row { basic: xj, terms: Terms::from_sorted(def) };
        self.vars[xi].row = None;
        self.vars[xj].row = Some(r);
        self.violated.remove(&xi);
        self.sync_violated(xj);
        self.pivots += 1;
        crate::profile::add(cx, "pivots", 1);
        if self.pivots.is_multiple_of(PIVOTS_PER_READ) {
            crate::profile::checkpoint(cx);
        }
    }

    /// Lightweight tableau profiling for hot paths: records O(1) dimensions on large tableaux so
    /// `--profile` never degrades simplex checks or minimisations to quadratic time.
    fn profile_tableau_light(&self, cx: Cx<'_>) {
        if !crate::profile::enabled(cx) {
            return;
        }
        if self.vars.len() + self.rows.len() <= 512 {
            self.profile_tableau(cx);
        } else {
            crate::profile::max(cx, "variables", self.vars.len() as u64);
            crate::profile::max(cx, "tableau_rows", self.rows.len() as u64);
        }
    }

    /// Maximum stored tableau sizes and rational bit lengths; never called on a clock.
    pub(crate) fn profile_tableau(&self, cx: Cx<'_>) {
        if !crate::profile::enabled(cx) {
            return;
        }
        crate::profile::add(cx, "tableau_scans", 1);
        crate::profile::add(cx, "pivots", 0);
        let mut numerator = 0;
        let mut denominator = 0;
        let mut observe = |q: &Q| {
            numerator = numerator.max(q.numer().bits());
            denominator = denominator.max(q.denom().bits());
        };
        let mut bounds = 0;
        for v in &self.vars {
            observe(&v.value);
            for b in [&v.lower, &v.upper].into_iter().flatten() {
                observe(&b.value);
                bounds += 1;
            }
        }
        for row in &self.rows {
            row.terms.for_each(|_, q| observe(q));
        }
        crate::profile::max(cx, "variables", self.vars.len() as u64);
        crate::profile::max(cx, "tableau_rows", self.rows.len() as u64);
        crate::profile::max(cx, "constraints", bounds);
        crate::profile::max(cx, "max_numerator_bits", numerator);
        crate::profile::max(cx, "max_denominator_bits", denominator);
    }

    /// Checks the invariants: every row holds under the current values, nonbasic variables are
    /// within their bounds, and the slack of every form equals the form. For tests.
    #[cfg(test)]
    pub(crate) fn assert_invariants(&self) {
        for (r, row) in self.rows.iter().enumerate() {
            assert_eq!(self.vars[row.basic].row, Some(r));
            let mut sum = Q::zero();
            let mut prev: Option<Var> = None;
            row.terms.for_each(|v, a| {
                sum += a * &self.vars[v].value;
                assert!(self.vars[v].row.is_none() && !a.is_zero());
                if let Some(p) = prev {
                    assert!(p < v);
                }
                prev = Some(v);
            });
            assert_eq!(sum, self.vars[row.basic].value, "row {r}");
        }
        for s in &self.vars {
            if s.row.is_none() {
                assert!(!s.below() && !s.above());
            }
        }
        let mut cols = vec![BTreeSet::new(); self.vars.len()];
        let mut total_terms = 0;
        let mut violated = BTreeSet::new();
        for (r, row) in self.rows.iter().enumerate() {
            update_cols_terms(&mut cols, r, &row.terms, true);
            total_terms += row.terms.len();
            let s = &self.vars[row.basic];
            if s.below() || s.above() {
                violated.insert(row.basic);
            }
        }
        assert_eq!(cols, self.cols);
        assert_eq!(total_terms, self.total_terms);
        assert_eq!(violated, self.violated);
        for (form, s) in &self.forms {
            let sum = form.iter().fold(Q::zero(), |sum, (v, a)| sum + a * &self.vars[*v].value);
            assert_eq!(sum, self.vars[*s].value);
        }
    }

    /// Whether every variable is within its bounds. For tests.
    #[cfg(test)]
    pub(crate) fn satisfied(&self) -> bool {
        self.vars.iter().all(|s| !s.below() && !s.above())
    }
}

/// Adds or removes row `r` from the column index of every variable in `terms`.
fn update_cols_slice(cols: &mut [BTreeSet<usize>], r: usize, terms: &[(Var, Q)], add: bool) {
    for (v, _) in terms {
        if add {
            cols[*v].insert(r);
        } else {
            cols[*v].remove(&r);
        }
    }
}

fn update_cols_terms(cols: &mut [BTreeSet<usize>], r: usize, terms: &Terms, add: bool) {
    terms.for_each(|v, _| {
        if add {
            cols[v].insert(r);
        } else {
            cols[v].remove(&r);
        }
    });
}

/// The coefficient of `v` in sorted terms.
fn coefficient(terms: &[(Var, Q)], v: Var) -> Option<&Q> {
    terms.binary_search_by_key(&v, |(w, _)| *w).ok().map(|i| &terms[i].1)
}

/// `acc += a x` over sorted terms, dropping the terms that cancel.
fn axpy(acc: &mut Vec<(Var, Q)>, x: &[(Var, Q)], a: &Q) {
    if a.is_zero() || x.is_empty() {
        return;
    }
    let old = std::mem::take(acc);
    acc.reserve(old.len() + x.len());
    let mut old = old.into_iter().peekable();
    let mut x = x.iter().peekable();
    loop {
        match (old.peek(), x.peek()) {
            (Some((u, _)), Some((v, _))) if u < v => acc.extend(old.next()),
            (Some((u, _)), Some((v, _))) if u == v => {
                let (u, c) = old.next().expect("peeked");
                let (_, d) = x.next().expect("peeked");
                let sum = c + a * d;
                if !sum.is_zero() {
                    acc.push((u, sum));
                }
            }
            (_, Some(_)) => {
                let (v, d) = x.next().expect("peeked");
                acc.push((*v, a * d));
            }
            (Some(_), None) => acc.extend(old.next()),
            (None, None) => break,
        }
    }
}

fn sorted<T: Ord>(mut tags: Vec<T>) -> Vec<T> {
    tags.sort();
    tags.dedup();
    tags
}

#[cfg(test)]
mod tests;
