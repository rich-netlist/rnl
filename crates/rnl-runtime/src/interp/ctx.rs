//! The context a statement is evaluated in, and the frame of a definition body being expanded.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::obj::{Lit, MemberKey, MemberRef, ObjId, Pos, RecId, SceneId, Segments, UnitId};
use super::unit::Header;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
    /// The body of an ordinary definition being expanded for one usage (9.4).
    Definition,
    /// A symbol body (9.2).
    Symbol,
}

/// The body of a definition being expanded, or a symbol body (6.9, 6.10, 9.2).
#[derive(Clone, Debug)]
pub struct Frame {
    pub kind: FrameKind,
    pub usage: Option<ObjId>,
    pub roles: Vec<(String, ObjId)>,
    /// Parameter values; None for a parameter neither passed nor given a default.
    pub params: Vec<(String, Option<Lit>)>,
    pub locals: Vec<(String, ObjId)>,
    pub local_dependencies: HashMap<String, Vec<ObjId>>,
    /// Written member/binding order and validity when created, before late checks (6.6).
    pub local_bindings: HashMap<String, (usize, usize, bool)>,
    pub local_binding_errors: HashSet<(usize, usize)>,
    pub evaluated_members: HashSet<usize>,
    /// Local names and the members that bind them, evaluated on first use (forward references).
    pub local_members: Vec<(String, MemberRef, usize)>,
    pub symbol: Option<ObjId>,
    pub definition: Option<ObjId>,
    pub generated: bool,
    pub selected: bool,
}

impl Frame {
    pub fn new(kind: FrameKind) -> Frame {
        Frame {
            kind,
            usage: None,
            roles: Vec::new(),
            params: Vec::new(),
            locals: Vec::new(),
            local_dependencies: HashMap::new(),
            local_bindings: HashMap::new(),
            local_binding_errors: HashSet::new(),
            evaluated_members: HashSet::new(),
            local_members: Vec::new(),
            symbol: None,
            definition: None,
            generated: false,
            selected: false,
        }
    }

    pub fn role(&self, name: &str) -> Option<ObjId> {
        self.roles.iter().find(|(n, _)| n == name).map(|(_, o)| *o)
    }

    pub fn param(&self, name: &str) -> Option<&Option<Lit>> {
        self.params.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    pub fn local(&self, name: &str) -> Option<ObjId> {
        self.locals.iter().find(|(n, _)| n == name).map(|(_, o)| *o)
    }

    pub fn set_local(&mut self, name: &str, v: ObjId) {
        if let Some(e) = self.locals.iter_mut().find(|(n, _)| n == name) {
            e.1 = v;
        } else {
            self.locals.push((name.to_string(), v));
        }
    }
}

pub type FrameRef = Rc<RefCell<Frame>>;

/// A name bound inside a nested `{…}`: the member that binds it, or its value once known (D4).
#[derive(Clone, Debug)]
pub enum Nested {
    Member(MemberRef, usize),
    Val(ObjId, Vec<ObjId>),
}

pub type NestedRef = Rc<RefCell<NestedNames>>;

/// The names bound inside a nested `{…}`: its own, and those of the set around it as they were
/// when this one was begun (D4), as a copy of them taken then would hold them. Each name keeps
/// every value this set gave it, with the count of this set's writes at the time, so that what
/// the set around it wrote later stays out of sight.
#[derive(Debug, Default)]
pub struct NestedNames {
    own: HashMap<(char, String), Vec<(u64, Nested)>>,
    writes: u64,
    outer: Option<(NestedRef, u64)>,
}

impl NestedNames {
    /// The names of a set begun inside the set of `outer`, which it sees as they are now.
    pub fn within(outer: Option<&NestedRef>) -> NestedNames {
        NestedNames { own: HashMap::new(), writes: 0, outer: outer.map(|o| (o.clone(), o.borrow().writes)) }
    }

    pub fn get(&self, key: &(char, String)) -> Option<Nested> {
        self.get_as_of(key, self.writes)
    }

    /// The value of a name after the first `writes` writes of this set.
    fn get_as_of(&self, key: &(char, String), writes: u64) -> Option<Nested> {
        let given = self.own.get(key).and_then(|values| values.iter().rev().find(|(at, _)| *at <= writes));
        if let Some((_, value)) = given {
            return Some(value.clone());
        }
        let (outer, seen) = self.outer.as_ref()?;
        outer.borrow().get_as_of(key, *seen)
    }

    pub fn insert(&mut self, key: (char, String), value: Nested) {
        self.writes += 1;
        self.own.entry(key).or_default().push((self.writes, value));
    }
}

/// The names whose definition bodies are being read: a body does not see the name it defines,
/// it means the outer definition of that name (6.9). (prefix, name) -> (member that binds it, unit).
pub type Defining = HashMap<(char, String), (MemberRef, UnitId)>;

/// A statement of a record, or of a definition body, by its record and its characters: what the
/// objects it makes are numbered by (the draft 0.3, 5.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StmtSpan {
    pub rec: Option<RecId>,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug)]
pub struct Ctx {
    /// The drawing level; None for packages and included file levels (no circuit).
    pub scene: Option<SceneId>,
    /// Where the text is written (names).
    pub unit: UnitId,
    /// The unit whose file's aliases the text is read with (16.5): `unit`, but for a record
    /// spliced into `unit`'s level from an included file, that file's unit (6.1).
    pub text: UnitId,
    pub rec: Option<RecId>,
    pub header: Rc<Header>,
    pub pos: Pos,
    pub frame: Option<FrameRef>,
    pub origin: Rc<str>,
    pub nested: Option<NestedRef>,
    pub member_key: MemberKey,
    /// The value came through a selection or generation.
    pub selected: bool,
    /// One selection written in this statement explicitly reaches lower levels (10.1).
    pub recursive_selection: bool,
    /// The statement contains a selection, even when all its flags are false.
    pub written_selection: bool,
    /// The level of the usage whose body is being evaluated.
    pub body_scene: Option<SceneId>,
    pub defining: Option<Rc<Defining>>,
    /// The unit whose names a definition body is resolved with (6.9).
    pub def_unit: Option<UnitId>,
    /// A record written above with `scope=` this subcircuit (2.6).
    pub scope_in: bool,
    /// The statement being evaluated: the member of the record, or in a definition body the member
    /// of the body (the draft 0.3, 5.9).
    pub stmt: Option<StmtSpan>,
    /// The segments of the pipes being evaluated, for the order of resolution (8.5).
    pub segments: Segments,
    /// The input retained by this segment, once its signature slots are matched (5.5).
    pub modifier_input: Cell<Option<(ObjId, bool)>>,
    /// Objects traversed by a sub-object reference in this segment. A role filler can remain
    /// valid even when the usage through which it was reached fails after symbol assignment.
    pub reference_dependencies: Rc<RefCell<Vec<ObjId>>>,
    /// Complete input of this description, checked as one language-scoped operation (2.8).
    pub language_inputs: Vec<ObjId>,
}

impl Ctx {
    pub fn with_dependencies(&self, dependencies: &[ObjId]) -> Ctx {
        let mut context = self.clone();
        context.reference_dependencies = Rc::new(RefCell::new(self.reference_dependencies.borrow().clone()));
        context.depend_on(dependencies);
        context
    }

    pub fn depend_on(&self, objects: &[ObjId]) {
        let mut dependencies = self.reference_dependencies.borrow_mut();
        for object in objects {
            if !dependencies.contains(object) {
                dependencies.push(*object);
            }
        }
    }

    pub fn frame_kind(&self) -> Option<FrameKind> {
        self.frame.as_ref().map(|f| f.borrow().kind)
    }

    pub fn in_symbol(&self) -> bool {
        self.frame_kind() == Some(FrameKind::Symbol)
    }

    pub fn in_definition(&self) -> bool {
        self.frame_kind() == Some(FrameKind::Definition)
    }

    /// The usage whose definition body this is.
    pub fn frame_usage(&self) -> Option<ObjId> {
        match &self.frame {
            Some(f) if f.borrow().kind == FrameKind::Definition => f.borrow().usage,
            _ => None,
        }
    }

    pub fn frame_generated(&self) -> bool {
        match &self.frame {
            Some(f) => {
                let f = f.borrow();
                f.kind == FrameKind::Definition && f.generated
            }
            None => false,
        }
    }

    /// Segment `k` of the pipe of the statement at this position.
    pub fn in_segment(&self, k: usize) -> Ctx {
        let mut c = self.clone();
        c.segments = self.segments.iter().copied().chain([(self.pos.len(), k)]).collect();
        c.modifier_input = Cell::default();
        c.reference_dependencies = Rc::new(RefCell::new(self.reference_dependencies.borrow().clone()));
        c
    }

    pub fn with_pos(&self, pos: Pos) -> Ctx {
        let mut c = self.clone();
        c.pos = pos;
        c
    }
}
