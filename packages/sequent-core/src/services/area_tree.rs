// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::types::hasura::core::{Area, AreaContest, Contest};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};

// A tree node that corresponds to an area
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct TreeNodeArea {
    pub id: String, // area id
    pub tenant_id: String,
    pub annotations: Option<Value>,
    pub election_event_id: String,
    pub parent_id: Option<String>,
}

// Extra data for an area. We'll use that to create a tree
// where all nodes have in "contest_ids" both their directly assigned
// contests and the contests inherited from their ancestors.
#[derive(PartialEq, Eq, Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContestsData {
    contest_ids: HashSet<String>,
}

impl From<&Area> for TreeNodeArea {
    fn from(area: &Area) -> Self {
        TreeNodeArea {
            id: area.id.clone(),
            tenant_id: area.tenant_id.clone(),
            annotations: area.annotations.clone(),
            election_event_id: area.election_event_id.clone(),
            parent_id: area.parent_id.clone(),
        }
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct TreeNode<T = ()> {
    pub area: Option<TreeNodeArea>,
    pub children: Vec<TreeNode<T>>,
    pub data: T,
}

impl<T> TreeNode<T>
where
    T: Clone + Default,
{
    // returns all nodes in the tree
    pub fn get_all_children(&self) -> Vec<TreeNodeArea> {
        let mut children: Vec<TreeNodeArea> = vec![];
        if let Some(area) = self.area.clone() {
            children.push(area);
        };
        let sub_children: Vec<TreeNodeArea> = self
            .children
            .iter()
            .map(|child| child.get_all_children())
            .flatten()
            .collect();
        children.extend(sub_children);
        children
    }

    // creates a tree from the list of nodes
    pub fn from_areas(areas: Vec<TreeNodeArea>) -> Result<TreeNode<T>> {
        let mut nodes: HashMap<String, TreeNode<T>> = HashMap::new();
        let mut parent_map: HashMap<String, Vec<String>> = HashMap::new();
        let mut root_ids: Vec<String> = Vec::new();

        // Initialize TreeNodes and parent map
        for area in areas.into_iter() {
            let id = area.id.clone();
            let parent_id = area.parent_id.clone();

            nodes.insert(
                id.clone(),
                TreeNode::<T> {
                    area: Some(area),
                    children: Vec::new(),
                    data: Default::default(), // this should change?
                },
            );

            if let Some(parent_id) = parent_id {
                parent_map.entry(parent_id).or_default().push(id);
            } else {
                root_ids.push(id);
            }
        }

        // Ensure all parent_ids are valid
        for (parent_id, _) in &parent_map {
            if !nodes.contains_key(parent_id) {
                return Err(anyhow!(
                    "Parent id {} not found in the tree structure",
                    parent_id
                ));
            }
        }

        let mut root_node = TreeNode::<T> {
            area: None,
            children: Vec::new(),
            data: Default::default(),
        };

        // Build the forest under a single root
        // as build_tree is recursive, we defined the visited var outside to
        // maintain state outside the multiple recursive calls
        let mut visited: HashSet<String> = HashSet::new();
        for root_id in root_ids {
            let child_node = TreeNode::<T>::build_tree(
                &root_id,
                &nodes,
                &mut visited,
                &parent_map,
            )?;
            root_node.children.push(child_node);
        }

        // Every valid node is reachable from a root. A remaining component
        // whose parents all exist must contain a cycle; do not silently omit it.
        if root_node.iter().filter(|node| node.area.is_some()).count()
            != nodes.len()
        {
            return Err(anyhow!("Loop detected in the tree structure"));
        }

        Ok(root_node)
    }

    // internal function used by from_areas
    fn build_tree<'a>(
        id: &'a str,
        nodes: &'a HashMap<String, TreeNode<T>>,
        visited: &mut HashSet<String>,
        parent_map: &'a HashMap<String, Vec<String>>,
    ) -> Result<TreeNode<T>> {
        if visited.contains(id) {
            return Err(anyhow!("Loop detected in the tree structure"));
        }

        visited.insert(id.to_string());
        let node = nodes.get(id).ok_or(anyhow!("Node not found"))?.clone();
        let mut new_node = TreeNode::<T> {
            area: node.area.clone(),
            children: Vec::new(),
            data: Default::default(), // this should change?
        };

        if let Some(children_ids) = parent_map.get(id) {
            for child_id in children_ids {
                let child_node = TreeNode::<T>::build_tree(
                    child_id, nodes, visited, parent_map,
                )?;
                new_node.children.push(child_node);
            }
        }

        visited.remove(id);
        Ok(new_node)
    }

    // find an area in the tree
    pub fn find_area(&self, area_id: &str) -> Option<TreeNode<T>> {
        if let Some(area) = self.area.clone() {
            if &area.id == area_id {
                return Some(self.clone());
            }
        }
        for leave in self.children.iter() {
            if let Some(area) = leave.find_area(area_id) {
                return Some(area);
            }
        }
        None
    }

    pub fn find_path_to_area(
        &self,
        area_id: &str,
    ) -> Option<Vec<TreeNodeArea>> {
        // Initialize the path and call the helper function
        let mut path: Vec<TreeNodeArea> = Vec::new();
        if Self::dfs(self, area_id, &mut path) {
            Some(path)
        } else {
            None
        }
    }

    // Depth First Helper function to recursively find the path
    fn dfs(
        node: &TreeNode<T>,
        area_id: &str,
        path: &mut Vec<TreeNodeArea>,
    ) -> bool {
        // Add current node to the path if it has an area
        if let Some(area) = &node.area {
            path.push(area.clone());
        }

        // Check if the current node is the target node
        if node.area.as_ref().map_or(false, |area| area.id == area_id) {
            return true;
        }

        // Recur for each child
        for child in &node.children {
            if Self::dfs(child, area_id, path) {
                return true;
            }
        }

        // If not found, backtrack
        if node.area.is_some() {
            path.pop();
        }
        false
    }

    // generate a tree where each node has the data of all related contests
    // note that areas spread down the tree
    pub fn get_contests_data_tree(
        &self,
        area_contests: &Vec<AreaContest>,
    ) -> TreeNode<ContestsData> {
        // Map<area_id, Set<contest_id>>
        let mut areas_map: HashMap<String, HashSet<String>> = HashMap::new();
        for area_contest in area_contests.iter() {
            areas_map
                .entry(area_contest.area_id.clone())
                .and_modify(|contest_ids| {
                    contest_ids.insert(area_contest.contest_id.clone());
                })
                .or_insert_with(|| {
                    let mut set = HashSet::new();
                    set.insert(area_contest.contest_id.clone());
                    set
                });
        }
        let root_data: ContestsData = Default::default();
        self.contests_data_tree(&root_data, &areas_map)
    }

    fn contests_data_tree(
        &self,
        parent_data: &ContestsData,
        // Map<area_id, Set<contest_id>>
        areas_map: &HashMap<String, HashSet<String>>,
    ) -> TreeNode<ContestsData> {
        // get contest ids inherited from parent
        let mut contest_ids = parent_data.contest_ids.clone();
        // get contest ids from self area
        if let Some(area) = self.area.clone() {
            if let Some(self_contests) = areas_map.get(&area.id) {
                contest_ids.extend(self_contests.clone());
            }
        }
        let data = ContestsData { contest_ids };
        let children: Vec<TreeNode<ContestsData>> = self
            .children
            .iter()
            .map(|child| {
                child.contests_data_tree(
                    &data, // Map<area_id, Set<contest_id>>
                    &areas_map,
                )
            })
            .collect();
        TreeNode::<ContestsData> {
            area: self.area.clone(),
            children: children,
            data: data,
        }
    }
}

impl TreeNode<ContestsData> {
    // For a given TreeNode of type ContestsData, return all
    // area-contests. Note that this will include
    // indirect/inherited ones.
    pub fn get_contest_matches(
        &self,
        contest_ids: &HashSet<String>,
    ) -> HashSet<AreaContest> {
        let mut set = HashSet::new();
        if let Some(area) = self.area.clone() {
            let own_area_contests: HashSet<AreaContest> = self
                .data
                .contest_ids
                .iter()
                .map(|contest_id| AreaContest {
                    id: area.id.clone(),
                    area_id: area.id.clone(),
                    contest_id: contest_id.clone(),
                })
                .collect();
            set.extend(own_area_contests);
        }
        for child in self.children.iter() {
            let child_set = child.get_contest_matches(contest_ids);
            set.extend(child_set);
        }
        set
    }
}

pub struct TreeNodeIter<'a, T> {
    queue: VecDeque<&'a TreeNode<T>>,
}

impl<'a, T> Iterator for TreeNodeIter<'a, T> {
    type Item = &'a TreeNode<T>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(node) = self.queue.pop_front() {
            for child in &node.children {
                self.queue.push_back(child);
            }
            Some(node)
        } else {
            None
        }
    }
}

impl<T> TreeNode<T> {
    pub fn iter(&self) -> TreeNodeIter<T> {
        let mut queue = VecDeque::new();
        queue.push_back(self);
        TreeNodeIter { queue }
    }
}

/// A read-only, flat index of an area tree for repeated lookups.
///
/// Areas are kept in the depth-first pre-order that
/// [`TreeNode::get_all_children`] lists them in, so the subtree of an area is
/// a contiguous slice and a lookup is one hash map access instead of a walk
/// over (and a clone of) the tree. When an area id appears more than once,
/// lookups find its first occurrence in that order, as
/// [`TreeNode::find_area`] does.
#[derive(Debug, Clone, Default)]
pub struct AreaTreeIndex {
    areas: Vec<TreeNodeArea>,
    parents: Vec<Option<usize>>,
    subtree_ends: Vec<usize>,
    positions: HashMap<String, usize>,
}

impl AreaTreeIndex {
    /// Builds the tree with [`TreeNode::from_areas`], so the same areas are
    /// accepted or rejected, and indexes it.
    pub fn from_areas(areas: Vec<TreeNodeArea>) -> Result<AreaTreeIndex> {
        let tree = TreeNode::<()>::from_areas(areas)?;
        Ok(AreaTreeIndex::from_tree(&tree))
    }

    pub fn from_tree<T>(tree: &TreeNode<T>) -> AreaTreeIndex {
        let mut index = AreaTreeIndex::default();
        index.add_subtree(tree, None);
        index
    }

    fn add_subtree<T>(&mut self, node: &TreeNode<T>, parent: Option<usize>) {
        let position = node.area.as_ref().map(|area| {
            let position = self.areas.len();
            self.areas.push(area.clone());
            self.parents.push(parent);
            self.subtree_ends.push(position + 1);
            self.positions.entry(area.id.clone()).or_insert(position);
            position
        });
        for child in &node.children {
            self.add_subtree(child, position.or(parent));
        }
        if let Some(position) = position {
            self.subtree_ends[position] = self.areas.len();
        }
    }

    pub fn len(&self) -> usize {
        self.areas.len()
    }

    pub fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    /// The area and all its descendants, in the order
    /// `find_area(area_id)?.get_all_children()` returns them.
    pub fn subtree(&self, area_id: &str) -> Option<&[TreeNodeArea]> {
        let position = *self.positions.get(area_id)?;
        Some(&self.areas[position..self.subtree_ends[position]])
    }

    /// The areas from a root down to the area, both included, as
    /// [`TreeNode::find_path_to_area`] returns them.
    pub fn path_to_area(&self, area_id: &str) -> Option<Vec<&TreeNodeArea>> {
        let mut path = vec![];
        let mut current = Some(*self.positions.get(area_id)?);
        while let Some(position) = current {
            path.push(&self.areas[position]);
            current = self.parents[position];
        }
        path.reverse();
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use crate::services::area_tree::*;

    fn get_fixture1() -> Vec<TreeNodeArea> {
        vec![
            TreeNodeArea {
                id: "grandad".into(), // area id
                tenant_id: "tenant".into(),
                election_event_id: "election".into(),
                annotations: None,
                parent_id: None,
            },
            TreeNodeArea {
                id: "father1".into(), // area id
                tenant_id: "tenant".into(),
                election_event_id: "election".into(),
                annotations: None,
                parent_id: Some("grandad".into()),
            },
            TreeNodeArea {
                id: "father2".into(), // area id
                tenant_id: "tenant".into(),
                election_event_id: "election".into(),
                annotations: None,
                parent_id: Some("grandad".into()),
            },
            TreeNodeArea {
                id: "child1".into(), // area id
                tenant_id: "tenant".into(),
                election_event_id: "election".into(),
                annotations: None,
                parent_id: Some("father1".into()),
            },
            TreeNodeArea {
                id: "child2".into(), // area id
                tenant_id: "tenant".into(),
                election_event_id: "election".into(),
                annotations: None,
                parent_id: Some("father1".into()),
            },
            TreeNodeArea {
                id: "child3".into(), // area id
                tenant_id: "tenant".into(),
                election_event_id: "election".into(),
                annotations: None,
                parent_id: Some("father2".into()),
            },
        ]
    }

    #[test]
    fn test_find_path() {
        assert_eq!(1, 1);
        let node_areas = get_fixture1();
        let tree = TreeNode::<()>::from_areas(node_areas).unwrap();
        let path = tree.find_path_to_area("child2").unwrap();
        let str_path: Vec<String> =
            path.into_iter().map(|val| val.id.clone()).collect();
        let expected_path: Vec<String> =
            vec!["grandad".into(), "father1".into(), "child2".into()];
        assert_eq!(str_path, expected_path);

        let path = tree.find_path_to_area("child3").unwrap();
        let str_path: Vec<String> =
            path.into_iter().map(|val| val.id.clone()).collect();
        let expected_path: Vec<String> =
            vec!["grandad".into(), "father2".into(), "child3".into()];
        assert_eq!(str_path, expected_path);
    }

    fn area(id: &str, parent_id: Option<&str>) -> TreeNodeArea {
        TreeNodeArea {
            id: id.into(),
            tenant_id: "tenant".into(),
            election_event_id: "election".into(),
            annotations: None,
            parent_id: parent_id.map(Into::into),
        }
    }

    #[test]
    fn from_areas_rejects_self_parent() {
        let mut node_areas = get_fixture1();
        node_areas.push(area("self", Some("self")));
        assert!(TreeNode::<()>::from_areas(node_areas).is_err());
    }

    #[test]
    fn from_areas_rejects_parent_cycle() {
        let mut node_areas = get_fixture1();
        node_areas.push(area("cycle_a", Some("cycle_b")));
        node_areas.push(area("cycle_b", Some("cycle_a")));
        node_areas.push(area("cycle_child", Some("cycle_a")));
        assert!(TreeNode::<()>::from_areas(node_areas).is_err());
    }

    /// Every lookup of the index equals the tree walk it replaces.
    fn assert_index_matches_tree(node_areas: Vec<TreeNodeArea>) {
        let tree = TreeNode::<()>::from_areas(node_areas.clone()).unwrap();
        let index = AreaTreeIndex::from_areas(node_areas.clone()).unwrap();
        assert_eq!(index.len(), tree.get_all_children().len());
        for area in &node_areas {
            let expected = tree.find_area(&area.id).unwrap().get_all_children();
            assert_eq!(index.subtree(&area.id).unwrap(), expected.as_slice());

            let expected_path = tree.find_path_to_area(&area.id).unwrap();
            let path: Vec<TreeNodeArea> = index
                .path_to_area(&area.id)
                .unwrap()
                .into_iter()
                .cloned()
                .collect();
            assert_eq!(path, expected_path);
        }
        assert!(!index.is_empty());
        assert!(index.subtree("missing").is_none());
        assert!(index.path_to_area("missing").is_none());
    }

    #[test]
    fn an_election_without_areas_has_an_empty_index() {
        let index = AreaTreeIndex::from_areas(vec![]).unwrap();
        assert!(index.is_empty());
        assert_eq!(index.len(), 0);
        assert!(index.subtree("any").is_none());
    }

    #[test]
    fn area_tree_index_matches_the_tree_walks() {
        assert_index_matches_tree(get_fixture1());

        // four levels, listed out of order so that the order of children
        // comes from the list, not from the ids
        let mut node_areas = vec![];
        for root in 0..3 {
            node_areas.push(area(&format!("r{root}"), None));
            for district in 0..3 {
                let district_id = format!("r{root}d{district}");
                node_areas.push(area(&district_id, Some(&format!("r{root}"))));
                for section in 0..2 {
                    let section_id = format!("{district_id}s{section}");
                    node_areas.push(area(&section_id, Some(&district_id)));
                    for leaf in 0..4 {
                        node_areas.push(area(
                            &format!("{section_id}l{leaf}"),
                            Some(&section_id),
                        ));
                    }
                }
            }
        }
        node_areas.reverse();
        node_areas.rotate_left(17);
        assert_index_matches_tree(node_areas);
    }

    #[test]
    fn area_tree_index_rejects_what_the_tree_rejects() {
        let mut node_areas = get_fixture1();
        node_areas.push(area("cycle_a", Some("cycle_b")));
        node_areas.push(area("cycle_b", Some("cycle_a")));
        assert!(AreaTreeIndex::from_areas(node_areas).is_err());

        let mut node_areas = get_fixture1();
        node_areas.push(area("orphan", Some("missing")));
        assert!(AreaTreeIndex::from_areas(node_areas).is_err());
    }
}
