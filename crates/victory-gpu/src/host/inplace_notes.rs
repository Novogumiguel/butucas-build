//! The list's notes of the constant buffers its draws read where they lie
//! (`VICTORY_TABLES_INPLACE`, [`crate::port_cbv::inplace_on`]): kept in
//! `Deferred` beside the writes of title memory the steps make, so that a write
//! recorded after a draw to what the draw reads is told ([`HostList::inplace_hazard`]).

use super::HostList;

impl HostList {
    /// `VICTORY_TABLES_INPLACE`: a draw of the list reads the constant buffer of `len` bytes at
    /// `address` where it lies. `false` (not noted): the list holds too many already, or has
    /// written over the range before this: the table is made afresh then, as before.
    pub(crate) fn note_inplace(&self, address: usize, len: usize) -> bool {
        // (Most lists read tens of them; a list of thousands is one the old way copes with.)
        const MOST: usize = 8192;
        let mut deferred = self.deferred();
        if deferred.inplace.len() >= MOST {
            return false;
        }
        let end = address.saturating_add(len);
        if !deferred.written.is_empty() && deferred.written.iter().any(|&(from, to)| from < end && address < to) {
            return false;
        }
        if deferred.inplace.last() != Some(&(address, end)) {
            deferred.inplace.push((address, end));
        }
        true
    }

    /// Whether a write recorded after a constant buffer was noted by [`HostList::note_inplace`]
    /// touched it.
    pub(crate) fn inplace_hazard(&self) -> bool {
        self.deferred().inplace_hazard
    }

    /// The constant buffers noted by [`HostList::note_inplace`] (address, end).
    pub(crate) fn inplace_ranges(&self) -> Vec<(usize, usize)> {
        self.deferred().inplace.clone()
    }
}
