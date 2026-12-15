//! The playlist tree of a stick: [`PlaylistNode`], and the nodes lifted to the top level
//! so that none is dropped (ADR-024 amendment).

use std::collections::{BTreeMap, BTreeSet};

use crate::pdb::model::Playlist;
use crate::pdb::{Database, PlaylistId, TrackId};

use super::issues::{Misplacement, NodeKind, PlaylistName};

/// A node of the playlist tree: a folder or a playlist (ADR-024). A folder's path, such as
/// `Sets/2026/Warm`, is the chain of names from the root.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlaylistNode {
    /// The node's id, which tells apart nodes of one name and joins them to
    /// [`Stick::database`](super::Stick::database).
    pub id: PlaylistId,
    /// Its name.
    pub name: String,
    /// A folder and its children, or a playlist and its tracks.
    pub kind: PlaylistKind,
}

/// What a [`PlaylistNode`] holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlaylistKind {
    /// A folder: its playlists and folders, in rekordbox's order.
    Folder(Vec<PlaylistNode>),
    /// A playlist: its tracks, in entry order, as the stick lists them. An entry naming a
    /// track the stick doesn't have is kept, and is an [`Issue`](super::Issue).
    Playlist(Vec<TrackId>),
}

impl PlaylistNode {
    /// The folder `id` named `name`, holding `children`.
    pub fn folder(id: PlaylistId, name: impl Into<String>, children: Vec<PlaylistNode>) -> Self {
        Self {
            id,
            name: name.into(),
            kind: PlaylistKind::Folder(children),
        }
    }

    /// The playlist `id` named `name`, of `tracks`.
    pub fn playlist(id: PlaylistId, name: impl Into<String>, tracks: Vec<TrackId>) -> Self {
        Self {
            id,
            name: name.into(),
            kind: PlaylistKind::Playlist(tracks),
        }
    }
}

/// Why a node is lifted, by id; resolved to a [`Misplacement`] once paths are known.
#[derive(Debug, Clone, Copy)]
enum Lift<'a> {
    /// The parent id, which the database doesn't have.
    MissingFolder(PlaylistId),
    /// The parent, a playlist.
    InPlaylist(&'a Playlist),
    /// The node has the lowest id of a loop of parents.
    FolderLoop,
}

/// The playlist tree of a database, with every node placed exactly once.
#[derive(Debug)]
pub(super) struct Tree {
    /// The nodes shown at the top level after the root's own, by id, and why.
    lifted: BTreeMap<PlaylistId, Misplacement>,
    /// Every node's path in the tree.
    paths: BTreeMap<PlaylistId, Vec<String>>,
}

impl Tree {
    /// The tree of `db`. A node the walk from the root through folders doesn't reach is
    /// lifted to the top level when its parent is missing, when its parent is a playlist,
    /// or when it has the lowest id of a loop of parents; any other such node stays under
    /// its parent.
    pub(super) fn new(db: &Database) -> Self {
        let raw = lifts(db);
        let mut paths = BTreeMap::new();
        let tops = top_level(db, &raw);
        for p in &tops {
            collect_paths(db, &raw, p, &mut Vec::new(), &mut paths);
        }
        let lifted = raw
            .iter()
            .map(|(&id, &lift)| {
                let reason = match lift {
                    Lift::MissingFolder(parent) => Misplacement::MissingFolder(parent),
                    Lift::InPlaylist(parent) => Misplacement::InPlaylist(name_of(&paths, parent)),
                    Lift::FolderLoop => Misplacement::FolderLoop,
                };
                (id, reason)
            })
            .collect();
        Self { lifted, paths }
    }

    /// The nodes shown at the top level after the root's own, by id, and why.
    pub(super) fn lifted(&self) -> &BTreeMap<PlaylistId, Misplacement> {
        &self.lifted
    }

    /// The [`PlaylistName`] of node `id`; `None` when the database has no such node.
    pub(super) fn name(&self, db: &Database, id: PlaylistId) -> Option<PlaylistName> {
        db.playlist(id).map(|p| name_of(&self.paths, p))
    }

    /// The tree: the root's own nodes, by sort order then id, then the lifted nodes, by id.
    pub(super) fn nodes(&self, db: &Database) -> Vec<PlaylistNode> {
        top_level(db, &self.lifted)
            .into_iter()
            .map(|p| node(db, &self.lifted, p))
            .collect()
    }
}

/// The [`PlaylistName`] of `p`, at its path in `paths`.
fn name_of(paths: &BTreeMap<PlaylistId, Vec<String>>, p: &Playlist) -> PlaylistName {
    PlaylistName {
        id: p.id(),
        path: paths.get(&p.id()).cloned().unwrap_or_default(),
        kind: if p.is_folder() {
            NodeKind::Folder
        } else {
            NodeKind::Playlist
        },
    }
}

/// The lifted nodes of `db`, by id, and why.
fn lifts(db: &Database) -> BTreeMap<PlaylistId, Lift<'_>> {
    let mut reached = BTreeSet::new();
    let mut pending = vec![None];
    while let Some(parent) = pending.pop() {
        for child in db.playlists().filter(|p| p.parent_id() == parent) {
            if reached.insert(child.id()) && child.is_folder() {
                pending.push(Some(child.id()));
            }
        }
    }
    db.playlists()
        .filter(|p| !reached.contains(&p.id()))
        .filter_map(|p| {
            // Unreached, so its parent is set.
            let parent_id = p.parent_id()?;
            let lift = match db.playlist(parent_id) {
                None => Lift::MissingFolder(parent_id),
                Some(parent) if !parent.is_folder() => Lift::InPlaylist(parent),
                Some(_) if lowest_of_loop(db, p.id()) => Lift::FolderLoop,
                Some(_) => return None,
            };
            Some((p.id(), lift))
        })
        .collect()
}

/// Whether `id` is in a loop of parents and has the loop's lowest id.
fn lowest_of_loop(db: &Database, id: PlaylistId) -> bool {
    let mut seen = BTreeSet::new();
    let mut at = id;
    loop {
        let Some(parent) = db.playlist(at).and_then(Playlist::parent_id) else {
            return false;
        };
        if parent == id {
            return seen.iter().all(|&other| id < other);
        }
        if !seen.insert(parent) {
            // A loop that doesn't hold `id`.
            return false;
        }
        at = parent;
    }
}

/// The children of folder `parent`, or the root's nodes for `None`, by sort order then id,
/// leaving out lifted nodes.
fn children_of<'a, V>(
    db: &'a Database,
    lifted: &BTreeMap<PlaylistId, V>,
    parent: Option<PlaylistId>,
) -> Vec<&'a Playlist> {
    let mut children: Vec<&Playlist> = db
        .playlists()
        .filter(|p| p.parent_id() == parent && !lifted.contains_key(&p.id()))
        .collect();
    children.sort_by_key(|p| (p.sort_order(), p.id()));
    children
}

/// The top level: the root's own nodes, then the lifted nodes, by id.
fn top_level<'a, V>(db: &'a Database, lifted: &BTreeMap<PlaylistId, V>) -> Vec<&'a Playlist> {
    let mut tops = children_of(db, lifted, None);
    tops.extend(lifted.keys().filter_map(|&id| db.playlist(id)));
    tops
}

/// The node of `p`, with its children. The recursion ends: every node is placed once.
fn node<V>(db: &Database, lifted: &BTreeMap<PlaylistId, V>, p: &Playlist) -> PlaylistNode {
    if p.is_folder() {
        let children = children_of(db, lifted, Some(p.id()))
            .into_iter()
            .map(|child| node(db, lifted, child))
            .collect();
        PlaylistNode::folder(p.id(), p.name(), children)
    } else {
        let tracks = db.playlist_tracks(p.id()).collect();
        PlaylistNode::playlist(p.id(), p.name(), tracks)
    }
}

/// Records the path of `p` and of everything under it, `above` being its parents' names.
fn collect_paths<V>(
    db: &Database,
    lifted: &BTreeMap<PlaylistId, V>,
    p: &Playlist,
    above: &mut Vec<String>,
    paths: &mut BTreeMap<PlaylistId, Vec<String>>,
) {
    above.push(p.name().to_owned());
    paths.insert(p.id(), above.clone());
    if p.is_folder() {
        for child in children_of(db, lifted, Some(p.id())) {
            collect_paths(db, lifted, child, above, paths);
        }
    }
    above.pop();
}
