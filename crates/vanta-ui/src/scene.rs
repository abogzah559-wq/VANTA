//! Shows a layout tree with composition visuals.
//!
//! A node that is shown has a visual; it sits in the visual of its nearest
//! shown ancestor (or the scene's root), so a visual moves with its parent
//! and only frames that changed are written. After a layout,
//! [`Scene::apply`] moves and sizes the visuals whose frame changed; when
//! nothing changed it does nothing. A node set to animate
//! ([`Scene::animate`]) springs to its new frame instead.
//!
//! What a scroll node holds is placed in its content as if it were not
//! scrolled: whoever shows the scroll node moves the container its content
//! goes in ([`Scene::show_holding`]), so scrolling writes one offset.
//!
//! A node may be shown while it is out of the tree (a collapsed panel):
//! its visual waits outside the scene, and goes into its nearest shown
//! ancestor's visual (or the root) once a layout finds it in the tree,
//! under what follows it there (a page under the dialogs over it); taken
//! out again, it leaves the scene with what it holds.
//!
//! A node shown before its shown ancestor (a row's control, made before
//! its row) goes into that ancestor's visual when the scene settles
//! ([`Scene::settle`]), in the order the nodes were shown.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use windows::core::{Interface, Result};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use crate::layout::{Kind, NodeId, Rect, Tree};
use crate::motion::{Animated, Motion, Spring};

struct Shown {
    visual: ContainerVisual,
    /// What the visuals of the nodes under it go in: its visual, or a
    /// container in it ([`Scene::show_holding`]).
    holds: ContainerVisual,
    /// The node whose visual holds this one; none for the scene's root.
    holder: Option<NodeId>,
    /// Its visual is in its holder's (or the root): not while the node is
    /// out of the tree with no shown ancestor.
    parented: bool,
    /// Springs to its new frames (see [`Scene::animate`]) or to the next
    /// one ([`Scene::spring_once`]).
    animated: Option<Springs>,
    /// Its offset and size as last written.
    at: [f32; 4],
    /// Its visual is in another window's ([`Scene::show_apart`]): it stays
    /// there.
    apart: bool,
    /// When it was shown: nodes going into a holder together go in this
    /// order.
    order: u64,
}

/// How a node's visual takes its new frames.
struct Springs {
    animated: Animated,
    /// The spring of its next new frame; none: at once.
    spring: Option<Spring>,
    /// Every new frame springs, not only the next.
    always: bool,
}

pub struct Scene {
    root: ContainerVisual,
    shown: HashMap<NodeId, Shown>,
    /// The next node shown is the next in this order.
    next: u64,
    /// The build has shown what is no part's ([`Scene::built`]).
    built: bool,
}

impl Scene {
    /// A scene under `root` (a window's root visual, in DIPs).
    pub fn new(root: ContainerVisual) -> Self {
        Self {
            root,
            shown: HashMap::new(),
            next: 0,
            built: false,
        }
    }

    /// The build has shown what it made itself, in order: what goes
    /// straight into the root from now on (a page, whenever it is made or
    /// put in the tree) goes under what follows it in the tree (the title
    /// bar, what floats).
    pub fn built(&mut self) {
        self.built = true;
    }

    /// Shows `node` with `visual`, above what its holder already shows. Show
    /// a node's ancestors before it.
    pub fn show(&mut self, tree: &Tree, node: NodeId, visual: &ContainerVisual) -> Result<()> {
        self.show_holding(tree, node, visual, visual)
    }

    /// Shows `node` with `visual` in `host`, a visual of another window that
    /// shows it apart ([`Tree::set_apart`]): placed as if it were in its
    /// holder, which `host` stands for (the same DIPs), and kept there.
    pub fn show_apart(
        &mut self,
        tree: &Tree,
        node: NodeId,
        visual: &ContainerVisual,
        host: &ContainerVisual,
    ) -> Result<()> {
        let (holder, _) = self.ancestry(tree, node);
        host.Children()?.InsertAtTop(visual)?;
        let mut shown = Shown {
            visual: visual.clone(),
            holds: visual.clone(),
            holder,
            parented: true,
            animated: None,
            at: [f32::NAN; 4],
            apart: true,
            order: self.next,
        };
        self.next += 1;
        Self::place(tree, node, &mut shown)?;
        self.shown.insert(node, shown);
        Ok(())
    }

    /// Shows `node` with `visual`; the nodes under it go in `holds`, a
    /// container in `visual` at its top left that its owner may move (a
    /// scroll view's content).
    pub fn show_holding(
        &mut self,
        tree: &Tree,
        node: NodeId,
        visual: &ContainerVisual,
        holds: &ContainerVisual,
    ) -> Result<()> {
        let (holder, in_tree) = self.ancestry(tree, node);
        let parented = holder.is_some() || in_tree;
        if parented {
            self.put(tree, node, visual, holder, false)?;
        }
        let mut shown = Shown {
            visual: visual.clone(),
            holds: holds.clone(),
            holder,
            parented,
            animated: None,
            at: [f32::NAN; 4],
            apart: false,
            order: self.next,
        };
        self.next += 1;
        if parented {
            Self::place(tree, node, &mut shown)?;
        }
        self.shown.insert(node, shown);
        Ok(())
    }

    /// Puts `visual`, which shows `node`, in `holder`'s (none: the root):
    /// over what it shows or, `in_place`, under what follows the node in
    /// the tree; in the root always so after [`Scene::built`].
    fn put(
        &self,
        tree: &Tree,
        node: NodeId,
        visual: &ContainerVisual,
        holder: Option<NodeId>,
        in_place: bool,
    ) -> Result<()> {
        let to = holder.map_or(&self.root, |h| &self.shown[&h].holds);
        let next = if in_place || (self.built && holder.is_none()) {
            self.next_in(tree, node, holder, to)
        } else {
            None
        };
        match next {
            Some(next) => to.Children()?.InsertBelow(visual, next),
            None => to.Children()?.InsertAtTop(visual),
        }
    }

    /// `node`'s nearest shown ancestor, and whether it is in the tree
    /// (under its root).
    fn ancestry(&self, tree: &Tree, node: NodeId) -> (Option<NodeId>, bool) {
        let mut holder = None;
        let mut top = node;
        let mut at = tree.parent(node);
        while let Some(a) = at {
            if holder.is_none() && self.shown.contains_key(&a) {
                holder = Some(a);
            }
            top = a;
            at = tree.parent(a);
        }
        (holder, tree.root() == Some(top))
    }

    /// The visual that shows `node`, and the node it shows for: `node`'s own
    /// or, when it has none, its nearest ancestor's that has one.
    pub fn visual_of(&self, tree: &Tree, node: NodeId) -> Option<(NodeId, ContainerVisual)> {
        let mut at = Some(node);
        while let Some(n) = at {
            if let Some(s) = self.shown.get(&n) {
                return Some((n, s.visual.clone()));
            }
            at = tree.parent(n);
        }
        None
    }

    /// Stops showing `node` and what is shown under it.
    pub fn hide(&mut self, tree: &Tree, node: NodeId) -> Result<()> {
        if let Some(shown) = self.shown.remove(&node) {
            if let Some(parent) = shown.parented.then(|| shown.visual.Parent().ok()).flatten() {
                parent.Children()?.Remove(&shown.visual)?;
            }
        }
        // Their visuals went with it.
        self.shown.retain(|&n, _| {
            let mut at = tree.contains(n).then(|| tree.parent(n)).flatten();
            while let Some(a) = at {
                if a == node {
                    return false;
                }
                at = tree.parent(a);
            }
            true
        });
        Ok(())
    }

    /// Stops showing the nodes `tree` no longer has ([`Tree::remove`]).
    pub fn forget(&mut self, tree: &Tree) -> Result<()> {
        for (_, s) in self.shown.iter().filter(|(&n, _)| !tree.contains(n)) {
            // What another gone one holds goes with it.
            if !s.parented || s.holder.is_some_and(|h| !tree.contains(h)) {
                continue;
            }
            if let Ok(parent) = s.visual.Parent() {
                parent.Children()?.Remove(&s.visual)?;
            }
        }
        self.shown.retain(|&n, _| tree.contains(n));
        Ok(())
    }

    /// From now on `node`'s visual springs to a new frame with `spring`
    /// (none: takes it at once again, landing what moves). Its first frame
    /// is always taken at once.
    pub fn animate(
        &mut self,
        node: NodeId,
        motion: &Rc<Motion>,
        spring: Option<Spring>,
    ) -> Result<()> {
        let Some(shown) = self.shown.get_mut(&node) else {
            return Ok(());
        };
        shown.animated = match (spring, shown.animated.take()) {
            (Some(spring), Some(s)) => Some(Springs {
                spring: Some(spring),
                always: true,
                ..s
            }),
            (Some(spring), None) => Some(Springs {
                animated: Animated::new(motion, &shown.visual.cast()?)?,
                spring: Some(spring),
                always: true,
            }),
            (None, _) => None,
        };
        Ok(())
    }

    /// `node`'s visual springs to its next new frame with `spring` and
    /// takes the ones after it at once: a frame the user changed (a
    /// sidebar collapsing) moves, one the window's size changed does not.
    /// Its first frame is always taken at once.
    pub fn spring_once(&mut self, node: NodeId, motion: &Rc<Motion>, spring: Spring) -> Result<()> {
        let Some(shown) = self.shown.get_mut(&node) else {
            return Ok(());
        };
        match &mut shown.animated {
            Some(s) if s.always => {}
            Some(s) => s.spring = Some(spring),
            None => {
                shown.animated = Some(Springs {
                    animated: Animated::new(motion, &shown.visual.cast()?)?,
                    spring: Some(spring),
                    always: false,
                });
            }
        }
        Ok(())
    }

    /// Moves and sizes the visuals whose frame changed in the last layout.
    /// Returns how many were written.
    pub fn apply(&mut self, tree: &mut Tree) -> Result<usize> {
        // A node put in the tree or taken out of it is a change too.
        let changed: HashSet<NodeId> = tree.take_changed().into_iter().collect();
        if changed.is_empty() {
            return Ok(0);
        }
        let moved_in = self.rehome(tree, true)?;
        let mut written = 0;
        for (&node, shown) in &mut self.shown {
            if !tree.contains(node) || !shown.parented {
                continue;
            }
            // Its offset in its holder moves when it or a node between them
            // moved, or it went into another holder.
            let mut at = Some(node);
            let mut moved = moved_in.contains(&node);
            while let Some(n) = at.filter(|_| !moved) {
                if Some(n) == shown.holder {
                    break;
                }
                if changed.contains(&n) {
                    moved = true;
                    break;
                }
                at = tree.parent(n);
            }
            if moved && Self::place(tree, node, shown)? {
                written += 1;
            }
        }
        Ok(written)
    }

    /// Puts each shown node's visual in its nearest shown ancestor's,
    /// placed there: what a build shows before its holder (see the module).
    pub fn settle(&mut self, tree: &Tree) -> Result<()> {
        for node in self.rehome(tree, false)? {
            if let Some(shown) = self.shown.get_mut(&node) {
                Self::place(tree, node, shown)?;
            }
        }
        Ok(())
    }

    /// Puts each shown node's visual where the tree now has the node (see
    /// the module): in its nearest shown ancestor's, in the root, or out of
    /// the scene. Returns those that went into another holder.
    ///
    /// They go over what the holder shows, in the order they were shown;
    /// `in_place`, under what follows them in the tree.
    fn rehome(&mut self, tree: &Tree, in_place: bool) -> Result<HashSet<NodeId>> {
        let mut moves = Vec::new();
        for (&node, shown) in &self.shown {
            if !tree.contains(node) || shown.apart {
                continue;
            }
            // Most nodes still have the holder they were shown in.
            let mut at = tree.parent(node);
            while let Some(a) = at.filter(|a| !self.shown.contains_key(a)) {
                at = tree.parent(a);
            }
            if at.is_some() && at == shown.holder && shown.parented {
                continue;
            }
            let (holder, in_tree) = self.ancestry(tree, node);
            let parented = holder.is_some() || in_tree;
            if (holder, parented) != (shown.holder, shown.parented) {
                moves.push((node, holder, parented));
            }
        }
        moves.sort_by_key(|(node, ..)| self.shown[node].order);
        let mut moved_in = HashSet::new();
        for (node, holder, parented) in moves {
            let visual = self.shown[&node].visual.clone();
            if let Ok(parent) = visual.Parent() {
                parent.Children()?.Remove(&visual)?;
            }
            if parented {
                self.put(tree, node, &visual, holder, in_place)?;
                moved_in.insert(node);
            }
            if let Some(s) = self.shown.get_mut(&node) {
                s.holder = holder;
                s.parented = parented;
                s.at = [f32::NAN; 4];
            }
        }
        Ok(moved_in)
    }

    /// The visual in `to`, `holder`'s, of the first node after `node` in the
    /// tree.
    fn next_in(
        &self,
        tree: &Tree,
        node: NodeId,
        holder: Option<NodeId>,
        to: &ContainerVisual,
    ) -> Option<&ContainerVisual> {
        self.shown
            .iter()
            .filter(|(&n, s)| {
                n != node
                    && s.holder == holder
                    && s.parented
                    && !s.apart
                    && tree.contains(n)
                    && tree.is_before(node, n)
                    && s.visual.Parent().is_ok_and(|p| p == *to)
            })
            .reduce(|a, b| if tree.is_before(*b.0, *a.0) { b } else { a })
            .map(|(_, s)| &s.visual)
    }

    /// Writes its frame; whether it changed.
    fn place(tree: &Tree, node: NodeId, shown: &mut Shown) -> Result<bool> {
        let r = tree.absolute(node);
        let origin = match shown.holder {
            None => Rect::default(),
            Some(h) => {
                let mut o = tree.absolute(h);
                // In the content as if it were not scrolled.
                if let Kind::Scroll(_) = tree.kind(h) {
                    let (x, y) = tree.scroll_shift(h);
                    o.x += x;
                    o.y += y;
                }
                o
            }
        };
        let at = [r.x - origin.x, r.y - origin.y, r.w, r.h];
        if at == shown.at {
            return Ok(false);
        }
        // Its first frame in a holder is taken at once: the last one was
        // in another.
        let first = shown.at[0].is_nan();
        shown.at = at;
        let offset = Vector3 {
            X: at[0],
            Y: at[1],
            Z: 0.0,
        };
        let size = Vector2 { X: r.w, Y: r.h };
        if let Some(s) = &mut shown.animated {
            let spring = s.spring.filter(|_| !first);
            s.animated.offset(offset, spring)?;
            s.animated.size(size, spring)?;
            if !s.always && !first {
                s.spring = None;
            }
            return Ok(true);
        }
        shown.visual.SetOffset(offset)?;
        shown.visual.SetSize(size)?;
        Ok(true)
    }
}
