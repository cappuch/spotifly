//! The interface the UI talks to. All calls block, so they must be made from a
//! background thread.

use crate::{engine::Engine, model::*};
use anyhow::Result;

pub trait Backend: Send + Sync + 'static {
    fn me(&self) -> Result<User>;
    fn home(&self) -> Result<Home>;
    fn saved_albums(&self, offset: usize) -> Result<Page<Album>>;
    fn saved_tracks(&self, offset: usize) -> Result<Page<Track>>;
    fn followed_artists(&self) -> Result<Vec<Artist>>;
    fn playlists(&self) -> Result<Vec<Playlist>>;
    fn album(&self, id: &str) -> Result<Album>;
    fn album_tracks(&self, album: &Album, offset: usize) -> Result<Page<Track>>;
    fn playlist(&self, id: &str) -> Result<Playlist>;
    fn playlist_tracks(&self, id: &str, offset: usize) -> Result<Page<Track>>;
    fn artist(&self, id: &str) -> Result<ArtistDetail>;
    fn search(&self, query: &str) -> Result<SearchResults>;
    fn playback(&self) -> Result<Option<Playback>>;
    fn queue(&self) -> Result<Vec<Track>>;
    fn devices(&self) -> Result<Vec<Device>>;
    fn command(&self, command: Command) -> Result<()>;
    fn is_saved(&self, uri: &str) -> Result<bool>;
    fn set_saved(&self, uri: &str, saved: bool) -> Result<()>;
    fn add_to_playlist(&self, playlist_id: &str, track_uri: &str) -> Result<()>;
    fn lyrics(&self, track: &Track) -> Result<Lyrics>;
    fn art_bytes(&self, url: &str) -> Result<Vec<u8>>;
    /// The built-in audio player, if this backend has one.
    fn engine(&self) -> Option<&std::sync::Arc<Engine>> {
        None
    }
    /// How often playback state may be refreshed.
    fn poll_interval(&self) -> std::time::Duration;
}
