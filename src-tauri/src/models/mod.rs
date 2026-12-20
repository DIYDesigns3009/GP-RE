use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
	pub id: String,
	pub description: Option<String>,
	pub product_url: Option<String>,
	pub width: Option<i32>,
	pub height: Option<i32>,
	pub timestamp: i64,
	pub latitude: Option<f64>,
	pub longitude: Option<f64>,
	pub filename: Option<String>,
	pub mime_type: Option<String>,
	pub size: Option<i64>,
	pub favorite: bool,
	pub trashed: bool,
	pub media_key: Option<String>,
	pub dedup_key: Option<String>,
	pub synced_at: Option<i64>,
	pub quota_charged_bytes: Option<i64>,
	pub quota_exempt: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Collection {
	pub id: String,
	pub name: String,
	pub cover_item_id: Option<String>,
	#[serde(default)]
	pub cover_url: Option<String>,
	pub item_count: i32,
	pub created_at: Option<i64>,
	pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionItem {
	pub collection_id: String,
	pub item_id: String,
	pub added_at: Option<i64>,
	pub media: MediaItem,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchQuery {
	pub query: String,
	pub page_token: Option<String>,
	pub page_size: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
	pub items: Vec<MediaItem>,
	pub next_page_token: Option<String>,
	pub total_items: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupUploadRequest {
	pub upload_id: String,
	pub local_path: String,
	pub mime_type: String,
	pub file_size: i64,
	pub offset: i64,
	pub complete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceFingerprint {
	pub device_id: String,
	pub android_id: String,
	pub build_fingerprint: String,
	pub model: String,
	pub manufacturer: String,
	pub brand: String,
	pub os_version: String,
	pub sdk_int: i32,
}

#[derive(Debug, Clone)]
pub struct PhotosFeRequest {
	pub method: PhotosFeMethod,
	pub payload: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotosFeMethod {
	PhotosCreateCollectionComment,
	PhotosDeleteItems,
	PhotosReadItemsById,
}

impl PhotosFeMethod {
	pub fn service_name(&self) -> &'static str {
		"social.frontend.photos.data.v1.PhotosFeService"
	}

	pub fn method_name(&self) -> &'static str {
		match self {
			PhotosFeMethod::PhotosCreateCollectionComment => "PhotosCreateCollectionComment",
			PhotosFeMethod::PhotosDeleteItems => "PhotosDeleteItems",
			PhotosFeMethod::PhotosReadItemsById => "PhotosReadItemsById",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentDataMethod {
	CreateInteractionStream,
	PhotosGetQueryDirection,
	PhotosGetAgentSuggestions,
}

impl AgentDataMethod {
	pub fn service_name(&self) -> &'static str {
		"social.frontend.photos.agentdata.v1.PhotosAgentDataService"
	}

	pub fn method_name(&self) -> &'static str {
		match self {
			AgentDataMethod::CreateInteractionStream => "CreateInteractionStream",
			AgentDataMethod::PhotosGetQueryDirection => "PhotosGetQueryDirection",
			AgentDataMethod::PhotosGetAgentSuggestions => "PhotosGetAgentSuggestions",
		}
	}
}
