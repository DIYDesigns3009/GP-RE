use anyhow::{Context, Result};
use base64::Engine as _;
use bytes::Bytes;
use futures_core::Stream;
use prost::Message;
use reqwest::{Body, Client, StatusCode};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};
use std::time::{Duration, Instant};

use crate::device::DeviceIdentity;
use crate::models::{Collection, MediaItem};

struct PrefetchFileStream {
	rx: tokio::sync::mpsc::Receiver<std::io::Result<Bytes>>,
	sent: i64,
	total: i64,
	last_emit: Instant,
	on_progress: Arc<dyn Fn(&str, i64, i64) + Send + Sync>,
}

impl PrefetchFileStream {
	fn spawn(
		path: std::path::PathBuf,
		offset: i64,
		total: i64,
		on_progress: Arc<dyn Fn(&str, i64, i64) + Send + Sync>,
	) -> Self {
		let (tx, rx) = tokio::sync::mpsc::channel(8);
		tokio::task::spawn_blocking(move || {
			let mut file = match std::fs::File::open(&path) {
				Ok(f) => f,
				Err(e) => {
					let _ = tx.blocking_send(Err(e));
					return;
				}
			};
			if offset > 0 {
				if let Err(e) = file.seek(SeekFrom::Start(offset as u64)) {
					let _ = tx.blocking_send(Err(e));
					return;
				}
			}
			const CHUNK_SIZE: usize = 2 * 1024 * 1024;
			loop {
				let mut buf = vec![0u8; CHUNK_SIZE];
				let mut filled = 0usize;
				while filled < CHUNK_SIZE {
					match file.read(&mut buf[filled..]) {
						Ok(0) => break,
						Ok(n) => filled += n,
						Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
						Err(e) => {
							let _ = tx.blocking_send(Err(e));
							return;
						}
					}
				}
				if filled == 0 {
					break;
				}
				buf.truncate(filled);
				if tx.blocking_send(Ok(Bytes::from(buf))).is_err() {
					return;
				}
			}
		});
		Self {
			rx,
			sent: offset,
			total,
			last_emit: Instant::now(),
			on_progress,
		}
	}
}

impl Stream for PrefetchFileStream {
	type Item = std::io::Result<Bytes>;

	fn poll_next(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
		let this = self.get_mut();
		match this.rx.poll_recv(cx) {
			Poll::Pending => Poll::Pending,
			Poll::Ready(None) => Poll::Ready(None),
			Poll::Ready(Some(Err(e))) => Poll::Ready(Some(Err(e))),
			Poll::Ready(Some(Ok(chunk))) => {
				this.sent += chunk.len() as i64;
				let now = Instant::now();
				if this.sent >= this.total
					|| now.duration_since(this.last_emit) >= Duration::from_millis(120)
				{
					this.last_emit = now;
					(this.on_progress)("uploading", this.sent.min(this.total), this.total);
				}
				Poll::Ready(Some(Ok(chunk)))
			}
		}
	}
}

#[derive(Clone)]
pub struct GrpcWebClient {
	http: Client,
	upload_http: Client,
	upload_http1: Client,
	upload_http3: Option<Client>,
	base_url: String,
	device: DeviceIdentity,
	access_token: String,
}

enum ResumeProbe {
	Completed(Bytes),
	Offset(i64),
	Expired,
}

fn parse_range_next_offset(range_header: &str, file_size: i64) -> i64 {
	let trimmed = range_header.trim();
	let rest = trimmed.strip_prefix("bytes=").unwrap_or(trimmed);
	if let Some((_, end_str)) = rest.split_once('-') {
		if let Ok(end) = end_str.trim().parse::<i64>() {
			let next = end.saturating_add(1);
			if next > 0 && next < file_size {
				return next;
			}
		}
	}
	0
}

#[derive(prost::Message, Clone)]
pub struct GoogleRpcAny {
	#[prost(string, tag = "1")]
	pub type_url: String,
	#[prost(bytes = "vec", tag = "2")]
	pub value: Vec<u8>,
}

#[derive(prost::Message, Clone)]
pub struct GoogleRpcStatus {
	#[prost(int32, tag = "1")]
	pub code: i32,
	#[prost(string, tag = "2")]
	pub message: String,
	#[prost(message, repeated, tag = "3")]
	pub details: Vec<GoogleRpcAny>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosGetG1EligibilityRequest {}

#[derive(prost::Message, Clone)]
pub struct G1IneligibleReason {
	#[prost(bytes = "vec", optional, tag = "1")]
	pub country_not_whitelisted: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "2")]
	pub dasher_user: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "3")]
	pub unicorn_account: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "4")]
	pub family_plan_receiver: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "5")]
	pub platform_incompatible: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "6")]
	pub sponsored_membership: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "7")]
	pub drive_subscriber: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "8")]
	pub storage_upsell_onramp_missing: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "9")]
	pub version_too_old: Option<Vec<u8>>,
	#[prost(bytes = "vec", optional, tag = "10")]
	pub other: Option<Vec<u8>>,
}

#[derive(prost::Message, Clone)]
pub struct G1EligibilityStatus {
	#[prost(bytes = "vec", optional, tag = "1")]
	pub eligible: Option<Vec<u8>>,
	#[prost(message, optional, tag = "2")]
	pub ineligible: Option<G1IneligibleReason>,
}

#[derive(prost::Message, Clone)]
pub struct G1EligibilityWrapper {
	#[prost(message, optional, tag = "2")]
	pub status: Option<G1EligibilityStatus>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosGetG1EligibilityResponse {
	#[prost(message, optional, tag = "2")]
	pub eligibility: Option<G1EligibilityWrapper>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosReadStorageQuotaRequest {
	#[prost(int32, optional, tag = "1")]
	pub mode: Option<i32>,
	#[prost(bool, optional, tag = "7")]
	pub include_g1_eligibility: Option<bool>,
}

#[derive(prost::Message, Clone)]
pub struct StorageQuotaProto {
	#[prost(int64, optional, tag = "1")]
	pub used_bytes: Option<i64>,
	#[prost(int64, optional, tag = "2")]
	pub limit_bytes: Option<i64>,
	#[prost(bool, optional, tag = "3")]
	pub unlimited: Option<bool>,
	#[prost(int64, optional, tag = "4")]
	pub photos_used_bytes: Option<i64>,
	#[prost(int64, optional, tag = "7")]
	pub field_7: Option<i64>,
	#[prost(int64, optional, tag = "8")]
	pub field_8: Option<i64>,
	#[prost(int32, optional, tag = "11")]
	pub status_enum: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosReadStorageQuotaResponse {
	#[prost(message, optional, tag = "1")]
	pub quota: Option<StorageQuotaProto>,
	#[prost(message, optional, tag = "2")]
	pub g1_eligibility: Option<G1EligibilityWrapper>,
}

#[derive(prost::Message, Clone)]
pub struct UploadSessionInitProto {
	#[prost(int32, optional, tag = "1")]
	pub upload_mode: Option<i32>,
	#[prost(int32, optional, tag = "2")]
	pub media_type: Option<i32>,
	#[prost(int32, optional, tag = "3")]
	pub source_type: Option<i32>,
	#[prost(int32, optional, tag = "4")]
	pub storage_policy: Option<i32>,
	#[prost(int32, optional, tag = "5")]
	pub width: Option<i32>,
	#[prost(int32, optional, tag = "6")]
	pub height: Option<i32>,
	#[prost(int64, optional, tag = "7")]
	pub file_size: Option<i64>,
	#[prost(string, optional, tag = "9")]
	pub album_key: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosTimestampProto {
	#[prost(int64, optional, tag = "1")]
	pub seconds: Option<i64>,
	#[prost(int32, optional, tag = "2")]
	pub nanos: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct DeviceClientInfoProto {
	#[prost(string, optional, tag = "1")]
	pub serial: Option<String>,
	#[prost(string, optional, tag = "3")]
	pub model: Option<String>,
	#[prost(string, optional, tag = "4")]
	pub manufacturer: Option<String>,
	#[prost(int32, optional, tag = "5")]
	pub sdk_int: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct CreateMediaItemBlueprintProto {
	#[prost(bytes = "vec", optional, tag = "1")]
	pub upload_token: Option<Vec<u8>>,
	#[prost(string, optional, tag = "2")]
	pub filename: Option<String>,
	#[prost(bytes = "vec", optional, tag = "3")]
	pub sha1_hash: Option<Vec<u8>>,
	#[prost(message, optional, tag = "4")]
	pub creation_timestamp: Option<PhotosTimestampProto>,
	#[prost(int32, optional, tag = "7")]
	pub storage_policy: Option<i32>,
	#[prost(message, optional, tag = "8")]
	pub media_mask: Option<MediaItemMaskProto>,
	#[prost(int32, optional, tag = "10")]
	pub upload_resolution: Option<i32>,
	#[prost(int32, optional, tag = "17")]
	pub timezone_offset_minutes: Option<i32>,
	#[prost(string, optional, tag = "19")]
	pub owner_package_name: Option<String>,
	#[prost(message, optional, tag = "21")]
	pub date_added_timestamp: Option<PhotosTimestampProto>,
	#[prost(int32, optional, tag = "33")]
	pub upload_origin: Option<i32>,
	#[prost(fixed32, optional, tag = "34")]
	pub crc32c: Option<u32>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosCreateMediaItemsRequest {
	#[prost(message, repeated, tag = "1")]
	pub items: Vec<CreateMediaItemBlueprintProto>,
	#[prost(message, optional, tag = "2")]
	pub device_info: Option<DeviceClientInfoProto>,
	#[prost(int32, repeated, tag = "3")]
	pub capabilities: Vec<i32>,
}

#[derive(prost::Message, Clone)]
pub struct MediaItemIdProto {
	#[prost(string, optional, tag = "1")]
	pub media_key: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct PhotoUrlProto {
	#[prost(string, optional, tag = "1")]
	pub url: Option<String>,
	#[prost(int64, optional, tag = "2")]
	pub width: Option<i64>,
	#[prost(int64, optional, tag = "3")]
	pub height: Option<i64>,
}

#[derive(prost::Message, Clone)]
pub struct PhotoMediaDataProto {
	#[prost(message, optional, tag = "1")]
	pub image: Option<PhotoUrlProto>,
}

#[derive(prost::Message, Clone)]
pub struct VideoMediaDataProto {
	#[prost(string, optional, tag = "1")]
	pub url: Option<String>,
	#[prost(message, optional, tag = "2")]
	pub image: Option<PhotoUrlProto>,
}

#[derive(prost::Message, Clone)]
pub struct MediaItemContentProto {
	#[prost(int32, optional, tag = "1")]
	pub media_type: Option<i32>,
	#[prost(message, optional, tag = "2")]
	pub photo: Option<PhotoMediaDataProto>,
	#[prost(message, optional, tag = "3")]
	pub video: Option<VideoMediaDataProto>,
}

#[derive(prost::Message, Clone)]
pub struct QuotaInfoProto {
	#[prost(int32, optional, tag = "1")]
	pub quota_charged_status: Option<i32>,
	#[prost(int64, optional, tag = "2")]
	pub quota_charged_bytes: Option<i64>,
	#[prost(int32, optional, tag = "3")]
	pub storage_policy: Option<i32>,
	#[prost(int32, optional, tag = "6")]
	pub exemption_reason: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct MediaItemTrashInfoProto {
	#[prost(int32, optional, tag = "1")]
	pub status: Option<i32>,
	#[prost(bool, optional, tag = "2")]
	pub flag: Option<bool>,
	#[prost(int64, optional, tag = "3")]
	pub trashed_timestamp_ms: Option<i64>,
	#[prost(int64, optional, tag = "4")]
	pub field_4: Option<i64>,
}

#[derive(prost::Message, Clone)]
pub struct MediaItemMetadataProto {
	#[prost(string, optional, tag = "3")]
	pub description: Option<String>,
	#[prost(string, optional, tag = "4")]
	pub filename: Option<String>,
	#[prost(int64, optional, tag = "7")]
	pub timestamp_ms: Option<i64>,
	#[prost(int64, optional, tag = "8")]
	pub modified_ms: Option<i64>,
	#[prost(int64, optional, tag = "9")]
	pub uploaded_ms: Option<i64>,
	#[prost(message, optional, tag = "16")]
	pub trash_info: Option<MediaItemTrashInfoProto>,
	#[prost(int64, optional, tag = "26")]
	pub size_bytes: Option<i64>,
	#[prost(message, optional, tag = "35")]
	pub quota_info: Option<QuotaInfoProto>,
}

#[derive(prost::Message, Clone)]
pub struct MediaItemProto {
	#[prost(string, optional, tag = "1")]
	pub media_key: Option<String>,
	#[prost(message, optional, tag = "2")]
	pub metadata: Option<MediaItemMetadataProto>,
	#[prost(message, optional, tag = "5")]
	pub content: Option<MediaItemContentProto>,
	#[prost(message, optional, tag = "6")]
	pub item_id: Option<MediaItemIdProto>,
}

#[derive(prost::Message, Clone)]
pub struct CreateMediaItemResultProto {
	#[prost(int32, optional, tag = "2")]
	pub status: Option<i32>,
	#[prost(message, optional, tag = "3")]
	pub item: Option<MediaItemProto>,
	#[prost(int32, optional, tag = "4")]
	pub rejection_reason: Option<i32>,
	#[prost(int32, optional, tag = "5")]
	pub field_5: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosCreateMediaItemsResponse {
	#[prost(message, repeated, tag = "1")]
	pub results: Vec<CreateMediaItemResultProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionIdProto {
	#[prost(string, optional, tag = "1")]
	pub media_key: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionTimestampsProto {
	#[prost(int64, optional, tag = "1")]
	pub start_ms: Option<i64>,
	#[prost(int64, optional, tag = "2")]
	pub end_ms: Option<i64>,
	#[prost(int64, optional, tag = "5")]
	pub updated_ms: Option<i64>,
	#[prost(int64, optional, tag = "8")]
	pub created_ms: Option<i64>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionMetadataProto {
	#[prost(string, optional, tag = "5")]
	pub title: Option<String>,
	#[prost(int32, optional, tag = "7")]
	pub item_count: Option<i32>,
	#[prost(message, optional, tag = "10")]
	pub timestamps: Option<CollectionTimestampsProto>,
	#[prost(string, optional, tag = "16")]
	pub f16: Option<String>,
	#[prost(message, optional, tag = "17")]
	pub f17: Option<CollectionIdProto>,
	#[prost(message, optional, tag = "18")]
	pub f18: Option<CollectionIdProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionCoverPhotoProto {
	#[prost(message, optional, tag = "1")]
	pub item_id: Option<CollectionIdProto>,
	#[prost(string, optional, tag = "4")]
	pub cover_url: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionCoverPhotosProto {
	#[prost(message, repeated, tag = "1")]
	pub photos: Vec<CollectionCoverPhotoProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionProto {
	#[prost(string, optional, tag = "1")]
	pub media_key: Option<String>,
	#[prost(message, optional, tag = "2")]
	pub metadata: Option<CollectionMetadataProto>,
	#[prost(message, optional, tag = "4")]
	pub collection_id: Option<CollectionIdProto>,
	#[prost(message, optional, tag = "16")]
	pub cover_photos: Option<CollectionCoverPhotosProto>,
}

#[derive(prost::Message, Clone)]
pub struct EmptyMaskProto {}

#[derive(prost::Message, Clone)]
pub struct MediaItemMetadataMaskProto {
	#[prost(message, optional, tag = "1")]
	pub f1: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "3")]
	pub f3: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "4")]
	pub f4: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "6")]
	pub f6: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "15")]
	pub f15: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "16")]
	pub f16: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "17")]
	pub f17: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "19")]
	pub f19: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "20")]
	pub f20: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "25")]
	pub f25: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "31")]
	pub f31: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "32")]
	pub f32: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "34")]
	pub f34: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "36")]
	pub f36: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "37")]
	pub f37: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "38")]
	pub f38: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "39")]
	pub f39: Option<EmptyMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct PhotoMediaDataMaskProto {
	#[prost(message, optional, tag = "2")]
	pub image: Option<EmptyMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct VideoMediaDataMaskProto {
	#[prost(message, optional, tag = "2")]
	pub image: Option<EmptyMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct MediaItemContentMaskProto {
	#[prost(message, optional, tag = "2")]
	pub photo: Option<PhotoMediaDataMaskProto>,
	#[prost(message, optional, tag = "3")]
	pub video: Option<VideoMediaDataMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct MediaItemMaskProto {
	#[prost(message, optional, tag = "1")]
	pub metadata: Option<MediaItemMetadataMaskProto>,
	#[prost(message, optional, tag = "5")]
	pub content: Option<MediaItemContentMaskProto>,
}

impl MediaItemMaskProto {
	pub fn full() -> Self {
		let e = || Some(EmptyMaskProto {});
		Self {
			metadata: Some(MediaItemMetadataMaskProto {
				f1: e(),
				f3: e(),
				f4: e(),
				f6: e(),
				f15: e(),
				f16: e(),
				f17: e(),
				f19: e(),
				f20: e(),
				f25: e(),
				f31: e(),
				f32: e(),
				f34: e(),
				f36: e(),
				f37: e(),
				f38: e(),
				f39: e(),
			}),
			content: Some(MediaItemContentMaskProto {
				photo: Some(PhotoMediaDataMaskProto { image: e() }),
				video: Some(VideoMediaDataMaskProto { image: e() }),
			}),
		}
	}
}

#[derive(prost::Message, Clone)]
pub struct CollectionMetadataMaskProto {
	#[prost(message, optional, tag = "2")]
	pub f2: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "3")]
	pub f3: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "4")]
	pub f4: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "7")]
	pub f7: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "8")]
	pub f8: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "10")]
	pub f10: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "11")]
	pub f11: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "12")]
	pub f12: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "13")]
	pub f13: Option<EmptyMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionAlbumMaskProto {
	#[prost(message, optional, tag = "1")]
	pub f1: Option<EmptyMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionCoverMaskProto {
	#[prost(message, optional, tag = "1")]
	pub f1: Option<EmptyMaskProto>,
	#[prost(message, optional, tag = "5")]
	pub f5: Option<EmptyMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionCoverRenderMaskProto {
	#[prost(message, optional, tag = "1")]
	pub f1: Option<EmptyMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionCoverPhotoMaskProto {
	#[prost(message, optional, tag = "1")]
	pub f1: Option<CollectionCoverRenderMaskProto>,
	#[prost(message, optional, tag = "2")]
	pub f2: Option<EmptyMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionCoverPhotosMaskProto {
	#[prost(message, optional, tag = "1")]
	pub item: Option<CollectionCoverPhotoMaskProto>,
}

#[derive(prost::Message, Clone)]
pub struct CollectionMaskProto {
	#[prost(message, optional, tag = "1")]
	pub metadata: Option<CollectionMetadataMaskProto>,
	#[prost(message, optional, tag = "4")]
	pub album: Option<CollectionAlbumMaskProto>,
	#[prost(message, optional, tag = "14")]
	pub cover_photos: Option<CollectionCoverPhotosMaskProto>,
	#[prost(message, optional, tag = "15")]
	pub cover: Option<CollectionCoverMaskProto>,
}

impl CollectionMaskProto {
	pub fn full() -> Self {
		let e = || Some(EmptyMaskProto {});
		Self {
			metadata: Some(CollectionMetadataMaskProto {
				f2: e(),
				f3: e(),
				f4: e(),
				f7: e(),
				f8: e(),
				f10: e(),
				f11: e(),
				f12: e(),
				f13: e(),
			}),
			album: Some(CollectionAlbumMaskProto { f1: e() }),
			cover_photos: Some(CollectionCoverPhotosMaskProto {
				item: Some(CollectionCoverPhotoMaskProto {
					f1: Some(CollectionCoverRenderMaskProto { f1: e() }),
					f2: e(),
				}),
			}),
			cover: Some(CollectionCoverMaskProto { f1: e(), f5: e() }),
		}
	}
}

#[derive(prost::Message, Clone)]
pub struct ReadCollectionPaginationProto {
	#[prost(int32, optional, tag = "1")]
	pub max_items: Option<i32>,
	#[prost(int32, optional, tag = "4")]
	pub mode: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct ReadCollectionTargetProto {
	#[prost(message, optional, tag = "1")]
	pub collection_id: Option<CollectionIdProto>,
	#[prost(message, optional, tag = "8")]
	pub pagination: Option<ReadCollectionPaginationProto>,
}

#[derive(prost::Message, Clone)]
pub struct ReadCollectionsInnerRequest {
	#[prost(message, repeated, tag = "1")]
	pub targets: Vec<ReadCollectionTargetProto>,
	#[prost(message, optional, tag = "2")]
	pub collection_mask: Option<CollectionMaskProto>,
	#[prost(message, optional, tag = "3")]
	pub media_mask: Option<MediaItemMaskProto>,
	#[prost(string, optional, tag = "5")]
	pub resume_token: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosReadCollectionsByIdRequest {
	#[prost(message, optional, tag = "1")]
	pub inner: Option<ReadCollectionsInnerRequest>,
}

#[derive(prost::Message, Clone)]
pub struct ReadCollectionsInnerResponse {
	#[prost(string, optional, tag = "1")]
	pub next_resume_token: Option<String>,
	#[prost(message, repeated, tag = "2")]
	pub collections: Vec<CollectionProto>,
	#[prost(message, repeated, tag = "3")]
	pub items: Vec<MediaItemProto>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosReadCollectionsByIdResponse {
	#[prost(message, optional, tag = "1")]
	pub inner: Option<ReadCollectionsInnerResponse>,
}

#[derive(prost::Message, Clone)]
pub struct SyncUserMediaInnerRequest {
	#[prost(message, optional, tag = "1")]
	pub media_mask: Option<MediaItemMaskProto>,
	#[prost(message, optional, tag = "2")]
	pub collection_mask: Option<CollectionMaskProto>,
	#[prost(string, optional, tag = "4")]
	pub resume_token: Option<String>,
	#[prost(string, optional, tag = "6")]
	pub sync_token: Option<String>,
	#[prost(int32, optional, tag = "7")]
	pub sync_mode: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSyncUserMediaRequest {
	#[prost(message, optional, tag = "1")]
	pub inner: Option<SyncUserMediaInnerRequest>,
}

#[derive(prost::Message, Clone)]
pub struct SyncUserMediaInnerResponse {
	#[prost(string, optional, tag = "1")]
	pub next_resume_token: Option<String>,
	#[prost(message, repeated, tag = "2")]
	pub items: Vec<MediaItemProto>,
	#[prost(message, repeated, tag = "3")]
	pub collections: Vec<CollectionProto>,
	#[prost(string, optional, tag = "6")]
	pub next_sync_token: Option<String>,
	#[prost(bool, optional, tag = "22")]
	pub sync_complete: Option<bool>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSyncUserMediaResponse {
	#[prost(message, optional, tag = "1")]
	pub inner: Option<SyncUserMediaInnerResponse>,
}

#[derive(prost::Message, Clone)]
pub struct FavoriteItemTargetProto {
	#[prost(message, optional, tag = "1")]
	pub item_id: Option<MediaItemIdProto>,
	#[prost(string, optional, tag = "2")]
	pub media_key: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct FavoriteStateProto {
	#[prost(int32, optional, tag = "1")]
	pub state: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSetFavoriteRequest {
	#[prost(message, repeated, tag = "1")]
	pub items: Vec<FavoriteItemTargetProto>,
	#[prost(message, optional, tag = "2")]
	pub state: Option<FavoriteStateProto>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSetFavoriteResponse {}

#[derive(prost::Message, Clone)]
pub struct PhotosDeleteItemsRequest {
	#[prost(int32, optional, tag = "2")]
	pub action: Option<i32>,
	#[prost(string, repeated, tag = "3")]
	pub item_keys: Vec<String>,
	#[prost(int32, optional, tag = "4")]
	pub source: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosDeleteItemsResponse {}

#[derive(prost::Message, Clone)]
pub struct PhotosCreateAlbumRequest {
	#[prost(string, optional, tag = "1")]
	pub title: Option<String>,
	#[prost(int64, optional, tag = "2")]
	pub timestamp_ms: Option<i64>,
	#[prost(int32, optional, tag = "3")]
	pub create_mode: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosCreateAlbumResponse {
	#[prost(message, optional, tag = "1")]
	pub collection_id: Option<CollectionIdProto>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosAddToAlbumRequest {
	#[prost(string, repeated, tag = "1")]
	pub item_keys: Vec<String>,
	#[prost(string, optional, tag = "2")]
	pub album_key: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosAddToAlbumResponse {}

#[derive(prost::Message, Clone)]
pub struct CollectionCoverTargetProto {
	#[prost(message, optional, tag = "1")]
	pub item_id: Option<MediaItemIdProto>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSetCollectionCoverRequest {
	#[prost(string, optional, tag = "1")]
	pub collection_key: Option<String>,
	#[prost(message, optional, tag = "4")]
	pub cover: Option<CollectionCoverTargetProto>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSetCollectionCoverResponse {}

#[derive(prost::Message, Clone)]
pub struct PhotosSetCollectionTitleRequest {
	#[prost(string, optional, tag = "1")]
	pub collection_key: Option<String>,
	#[prost(string, optional, tag = "2")]
	pub title: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSetCollectionTitleResponse {}

#[derive(prost::Message, Clone)]
pub struct PhotosRemoveCollectionsRequest {
	#[prost(string, repeated, tag = "1")]
	pub collection_keys: Vec<String>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosRemoveCollectionsResponse {}

#[derive(prost::Message, Clone)]
pub struct SetItemDateTimeEntryProto {
	#[prost(string, optional, tag = "1")]
	pub media_key: Option<String>,
	#[prost(double, optional, tag = "2")]
	pub timestamp_ms: Option<f64>,
	#[prost(int32, optional, tag = "3")]
	pub timezone_offset_min: Option<i32>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSetItemsDateTimeRequest {
	#[prost(message, repeated, tag = "1")]
	pub items: Vec<SetItemDateTimeEntryProto>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSetItemsDateTimeResponse {}

#[derive(prost::Message, Clone)]
pub struct SearchQueryWrapperProto {
	#[prost(string, optional, tag = "1")]
	pub query: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSearchUserItemsRequest {
	#[prost(message, optional, tag = "1")]
	pub search_query: Option<SearchQueryWrapperProto>,
	#[prost(int32, optional, tag = "4")]
	pub max_results: Option<i32>,
	#[prost(string, optional, tag = "5")]
	pub query_text: Option<String>,
}

#[derive(prost::Message, Clone)]
pub struct PhotosSearchUserItemsResponse {
	#[prost(message, repeated, tag = "1")]
	pub items: Vec<MediaItemProto>,
}

#[derive(Debug, Clone)]
pub struct UploadResult {
	pub media_key: String,
	pub sha1_base64: String,
	pub item: MediaItem,
}

#[derive(Debug, Clone)]
pub struct SyncPageResult {
	pub items: Vec<MediaItem>,
	pub collections: Vec<Collection>,
	pub next_resume_token: Option<String>,
	pub next_sync_token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum G1Eligibility {
	Unknown,
	Allowed,
	Ineligible,
	CountryNotWhitelisted,
	DasherRestricted,
	DriveSubscriber,
	UnicornAccount,
	FamilyPlanReceiver,
	PlatformIncompatible,
	SponsoredMembership,
	StorageUpsellOnrampMissing,
	VersionTooOld,
}

impl G1Eligibility {
	pub fn from_wrapper(wrapper: Option<&G1EligibilityWrapper>) -> Self {
		let Some(status) = wrapper.and_then(|w| w.status.as_ref()) else {
			return Self::Unknown;
		};
		if status.eligible.is_some() {
			return Self::Allowed;
		}
		if let Some(reason) = status.ineligible.as_ref() {
			if reason.country_not_whitelisted.is_some() {
				return Self::CountryNotWhitelisted;
			}
			if reason.dasher_user.is_some() {
				return Self::DasherRestricted;
			}
			if reason.drive_subscriber.is_some() {
				return Self::DriveSubscriber;
			}
			if reason.unicorn_account.is_some() {
				return Self::UnicornAccount;
			}
			if reason.family_plan_receiver.is_some() {
				return Self::FamilyPlanReceiver;
			}
			if reason.platform_incompatible.is_some() {
				return Self::PlatformIncompatible;
			}
			if reason.sponsored_membership.is_some() {
				return Self::SponsoredMembership;
			}
			if reason.storage_upsell_onramp_missing.is_some() {
				return Self::StorageUpsellOnrampMissing;
			}
			if reason.version_too_old.is_some() {
				return Self::VersionTooOld;
			}
			return Self::Ineligible;
		}
		Self::Unknown
	}

	pub fn is_unlimited(&self) -> bool {
		matches!(self, G1Eligibility::Allowed)
	}

	pub fn status_key(&self) -> &'static str {
		match self {
			G1Eligibility::Allowed => "allowed",
			G1Eligibility::Unknown => "unknown",
			_ => "restricted",
		}
	}

	pub fn label(&self) -> &'static str {
		match self {
			G1Eligibility::Allowed => "Google One Eligible",
			G1Eligibility::DasherRestricted => "Ineligible (Workspace / Dasher account)",
			G1Eligibility::CountryNotWhitelisted => "Ineligible (Country not supported)",
			G1Eligibility::DriveSubscriber => "Ineligible (Existing Drive subscriber)",
			G1Eligibility::UnicornAccount => "Ineligible (Supervised / Family Link account)",
			G1Eligibility::FamilyPlanReceiver => "Ineligible (Family plan member)",
			G1Eligibility::PlatformIncompatible => "Ineligible (Platform incompatible)",
			G1Eligibility::SponsoredMembership => "Ineligible (Sponsored membership)",
			G1Eligibility::StorageUpsellOnrampMissing => "Ineligible (No storage upsell onramp)",
			G1Eligibility::VersionTooOld => "Ineligible (App version too old)",
			G1Eligibility::Ineligible => "Ineligible for Google One",
			G1Eligibility::Unknown => "Unknown",
		}
	}
}

struct Sha1Hasher {
	state: [u32; 5],
	total_bytes: u64,
	buf: [u8; 64],
	buf_len: usize,
}

impl Sha1Hasher {
	fn new() -> Self {
		Self {
			state: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0],
			total_bytes: 0,
			buf: [0u8; 64],
			buf_len: 0,
		}
	}

	fn process_block(state: &mut [u32; 5], chunk: &[u8; 64]) {
		let mut w = [0u32; 80];
		for i in 0..16 {
			w[i] = u32::from_be_bytes([
				chunk[i * 4],
				chunk[i * 4 + 1],
				chunk[i * 4 + 2],
				chunk[i * 4 + 3],
			]);
		}
		for i in 16..80 {
			w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
		}
		let (mut a, mut b, mut c, mut d, mut e) =
			(state[0], state[1], state[2], state[3], state[4]);
		for (i, &wi) in w.iter().enumerate() {
			let (f, k) = match i {
				0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
				20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
				40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
				_ => (b ^ c ^ d, 0xCA62C1D6),
			};
			let temp = a
				.rotate_left(5)
				.wrapping_add(f)
				.wrapping_add(e)
				.wrapping_add(k)
				.wrapping_add(wi);
			e = d;
			d = c;
			c = b.rotate_left(30);
			b = a;
			a = temp;
		}
		state[0] = state[0].wrapping_add(a);
		state[1] = state[1].wrapping_add(b);
		state[2] = state[2].wrapping_add(c);
		state[3] = state[3].wrapping_add(d);
		state[4] = state[4].wrapping_add(e);
	}

	fn update(&mut self, mut data: &[u8]) {
		self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);
		if self.buf_len > 0 {
			let need = 64 - self.buf_len;
			let take = need.min(data.len());
			self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
			self.buf_len += take;
			data = &data[take..];
			if self.buf_len == 64 {
				let block = self.buf;
				Self::process_block(&mut self.state, &block);
				self.buf_len = 0;
			}
		}
		for chunk in data.chunks_exact(64) {
			let block: [u8; 64] = chunk.try_into().unwrap();
			Self::process_block(&mut self.state, &block);
		}
		let rem = data.chunks_exact(64).remainder();
		if !rem.is_empty() {
			self.buf[..rem.len()].copy_from_slice(rem);
			self.buf_len = rem.len();
		}
	}

	fn finalize(mut self) -> [u8; 20] {
		let bit_len = self.total_bytes.wrapping_mul(8);
		self.buf[self.buf_len] = 0x80;
		self.buf_len += 1;
		if self.buf_len > 56 {
			self.buf[self.buf_len..64].fill(0);
			let block = self.buf;
			Self::process_block(&mut self.state, &block);
			self.buf_len = 0;
		}
		self.buf[self.buf_len..56].fill(0);
		self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
		let block = self.buf;
		Self::process_block(&mut self.state, &block);

		let mut out = [0u8; 20];
		for (i, word) in self.state.iter().enumerate() {
			out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
		}
		out
	}
}

pub fn sha1_bytes(data: &[u8]) -> [u8; 20] {
	let mut hasher = Sha1Hasher::new();
	hasher.update(data);
	hasher.finalize()
}

const CRC32C_TABLE: [u32; 256] = {
	const POLY: u32 = 0x82F63B78;
	let mut table = [0u32; 256];
	let mut i = 0;
	while i < 256 {
		let mut crc = i as u32;
		let mut j = 0;
		while j < 8 {
			if (crc & 1) != 0 {
				crc = (crc >> 1) ^ POLY;
			} else {
				crc >>= 1;
			}
			j += 1;
		}
		table[i] = crc;
		i += 1;
	}
	table
};

fn crc32c_update(mut crc: u32, data: &[u8]) -> u32 {
	crc = !crc;
	for &b in data {
		crc = (crc >> 8) ^ CRC32C_TABLE[((crc ^ b as u32) & 0xFF) as usize];
	}
	!crc
}

async fn hash_file_streaming(
	path: std::path::PathBuf,
	file_size: i64,
	cancelled: Arc<AtomicBool>,
	on_progress: Arc<dyn Fn(&str, i64, i64) + Send + Sync>,
) -> Result<([u8; 20], u32)> {
	tokio::task::spawn_blocking(move || {
		if cancelled.load(AtomicOrdering::Relaxed) {
			anyhow::bail!("Upload cancelled");
		}
		let mut file = std::fs::File::open(&path)
			.with_context(|| format!("Failed to open file {}", path.display()))?;
		let mut hasher = Sha1Hasher::new();
		let mut crc: u32 = 0;
		let mut buf = vec![0u8; 1024 * 1024];
		let mut read_total: i64 = 0;
		let mut last_emit = Instant::now();
		loop {
			if cancelled.load(AtomicOrdering::Relaxed) {
				anyhow::bail!("Upload cancelled");
			}
			let n = file
				.read(&mut buf)
				.with_context(|| format!("Failed to read file {}", path.display()))?;
			if n == 0 {
				break;
			}
			hasher.update(&buf[..n]);
			crc = crc32c_update(crc, &buf[..n]);
			read_total += n as i64;
			let now = Instant::now();
			if !cancelled.load(AtomicOrdering::Relaxed)
				&& (read_total >= file_size
					|| now.duration_since(last_emit) >= Duration::from_millis(150))
			{
				last_emit = now;
				on_progress("hashing", read_total.min(file_size), file_size);
			}
		}
		Ok((hasher.finalize(), crc))
	})
	.await
	.context("File hashing task panicked")?
}

fn sanitize_upload_filename(name: &str) -> String {
	name.chars()
		.map(|c| if c >= ' ' && c <= '~' { c } else { '_' })
		.collect()
}

fn detect_mime_and_type(path: &Path) -> (&'static str, i32) {
	let ext = path
		.extension()
		.and_then(|e| e.to_str())
		.map(|e| e.to_ascii_lowercase())
		.unwrap_or_default();
	match ext.as_str() {
		"jpg" | "jpeg" => ("image/jpeg", 1),
		"png" => ("image/png", 1),
		"webp" => ("image/webp", 1),
		"gif" => ("image/gif", 1),
		"heic" | "heif" => ("image/heic", 1),
		"mp4" => ("video/mp4", 2),
		"mov" => ("video/quicktime", 2),
		"mkv" => ("video/x-matroska", 2),
		"webm" => ("video/webm", 2),
		_ => ("application/octet-stream", 1),
	}
}

fn media_item_from_proto(proto: &MediaItemProto, synced_at: i64) -> Option<MediaItem> {
	let key = proto
		.media_key
		.as_deref()
		.filter(|s| !s.is_empty())
		.or_else(|| {
			proto
				.item_id
				.as_ref()
				.and_then(|id| id.media_key.as_deref())
				.filter(|s| !s.is_empty())
		})?
		.to_string();
	let meta = proto.metadata.as_ref();
	let image = proto
		.content
		.as_ref()
		.and_then(|c| {
			c.photo
				.as_ref()
				.and_then(|p| p.image.as_ref())
				.or_else(|| c.video.as_ref().and_then(|v| v.image.as_ref()))
		});
	let fallback_video_url = proto
		.content
		.as_ref()
		.and_then(|c| c.video.as_ref())
		.and_then(|v| v.url.clone())
		.filter(|s| !s.is_empty());
	let media_type = proto.content.as_ref().and_then(|c| c.media_type).unwrap_or(1);
	let mime_type = if media_type == 2 {
		Some("video/mp4".to_string())
	} else {
		Some("image/jpeg".to_string())
	};
	let ts_sec = meta
		.and_then(|m| m.timestamp_ms.or(m.uploaded_ms).or(m.modified_ms))
		.map(|ms| if ms > 10_000_000_000 { ms / 1000 } else { ms });

	let quota_info = meta.and_then(|m| m.quota_info.as_ref());
	if let Some(q) = quota_info {
		tracing::info!(
			"QuotaInfo for {}: status={:?}, charged_bytes={:?}, storage_policy={:?}, exemption_reason={:?}",
			key,
			q.quota_charged_status,
			q.quota_charged_bytes,
			q.storage_policy,
			q.exemption_reason
		);
	}
	let quota_charged_bytes = quota_info.and_then(|q| q.quota_charged_bytes);
	let quota_exempt = quota_info.map(|q| {
		q.quota_charged_status == Some(2)
			|| q.exemption_reason.is_some_and(|r| r > 0)
			|| (q.quota_charged_status != Some(1) && q.quota_charged_bytes == Some(0))
	});
	let trashed = meta
		.and_then(|m| m.trash_info.as_ref())
		.is_some_and(|t| t.status == Some(3) || t.trashed_timestamp_ms.is_some_and(|ts| ts > 0));
	let size = meta.and_then(|m| m.size_bytes).filter(|&s| s > 0);

	Some(MediaItem {
		id: key.clone(),
		description: meta.and_then(|m| m.description.clone()).filter(|s| !s.is_empty()),
		product_url: image
			.and_then(|i| i.url.clone())
			.filter(|s| !s.is_empty())
			.or(fallback_video_url),
		width: image.and_then(|i| i.width).map(|v| v as i32),
		height: image.and_then(|i| i.height).map(|v| v as i32),
		timestamp: ts_sec.unwrap_or(synced_at),
		latitude: None,
		longitude: None,
		filename: meta.and_then(|m| m.filename.clone()).filter(|s| !s.is_empty()),
		mime_type,
		size,
		favorite: false,
		trashed,
		media_key: Some(key),
		dedup_key: None,
		synced_at: Some(synced_at),
		quota_charged_bytes,
		quota_exempt,
	})
}

fn collection_from_proto(proto: &CollectionProto, now: i64) -> Option<Collection> {
	let key = proto
		.media_key
		.as_deref()
		.filter(|s| !s.is_empty())
		.or_else(|| {
			proto
				.collection_id
				.as_ref()
				.and_then(|id| id.media_key.as_deref())
				.filter(|s| !s.is_empty())
		})?
		.to_string();
	let meta = proto.metadata.as_ref();
	let name = meta
		.and_then(|m| m.title.clone())
		.filter(|s| !s.trim().is_empty())
		.unwrap_or_else(|| "Untitled Album".to_string());
	let item_count = meta.and_then(|m| m.item_count).unwrap_or(0);
	let first_cover = proto
		.cover_photos
		.as_ref()
		.and_then(|cp| cp.photos.first());
	let cover_item_id = meta
		.and_then(|m| m.f17.as_ref())
		.and_then(|id| id.media_key.clone())
		.filter(|s| !s.is_empty() && !s.starts_with("http"))
		.or_else(|| {
			first_cover
				.and_then(|c| c.item_id.as_ref())
				.and_then(|id| id.media_key.clone())
				.filter(|s| !s.is_empty())
		})
		.or_else(|| {
			meta.and_then(|m| m.f16.clone())
				.filter(|s| !s.is_empty() && !s.starts_with("http"))
		});
	let cover_url = first_cover
		.and_then(|c| c.cover_url.clone())
		.filter(|s| s.starts_with("https://") || s.starts_with("http://"))
		.or_else(|| {
			meta.and_then(|m| m.f16.clone())
				.filter(|s| s.starts_with("https://") || s.starts_with("http://"))
		});
	let created_at = meta
		.and_then(|m| m.timestamps.as_ref())
		.and_then(|t| t.created_ms.or(t.start_ms))
		.filter(|&ms| ms > 0)
		.map(|ms| ms / 1000)
		.or(Some(now));
	let updated_at = meta
		.and_then(|m| m.timestamps.as_ref())
		.and_then(|t| t.updated_ms.or(t.end_ms))
		.filter(|&ms| ms > 0)
		.map(|ms| ms / 1000)
		.or(Some(now));
	Some(Collection {
		id: key,
		name,
		cover_item_id,
		cover_url,
		item_count,
		created_at,
		updated_at,
	})
}

impl GrpcWebClient {
	const PRODUCTION_HOST: &'static str = "https://photosdata-pa.googleapis.com";
	const UPLOAD_BACKGROUND_URL: &'static str =
		"https://photos.googleapis.com/data/upload/uploadmedia/background";
	const G1_ELIGIBILITY_PATH: &'static str =
		"/$rpc/social.frontend.photos.storagequotadata.v1.PhotosStorageQuotaDataService/PhotosGetG1Eligibility";
	const READ_STORAGE_QUOTA_PATH: &'static str = "/16058512267495448087/15402291563745533741";
	const SYNC_USER_MEDIA_PATH: &'static str = "/6439526531001121323/18047484249733410717";
	const READ_COLLECTIONS_BY_ID_PATH: &'static str = "/6439526531001121323/9561193437990853170";
	const CREATE_MEDIA_ITEMS_PATH: &'static str = "/6439526531001121323/16538846908252377752";
	const CREATE_ALBUM_PATH: &'static str = "/6439526531001121323/8386163679468898444";
	const ADD_TO_ALBUM_PATH: &'static str = "/6439526531001121323/484917746253879292";
	const SET_COLLECTION_COVER_PATH: &'static str = "/6439526531001121323/15930484509594168395";
	const SET_COLLECTION_TITLE_PATH: &'static str = "/6439526531001121323/16466587394238175348";
	const REMOVE_COLLECTIONS_PATH: &'static str = "/6439526531001121323/11165707358190966680";
	const SET_ITEMS_DATE_TIME_PATH: &'static str = "/6439526531001121323/17462398412150687934";
	const SET_FAVORITE_PATH: &'static str = "/6439526531001121323/5144645502632292153";
	const DELETE_ITEMS_PATH: &'static str = "/6439526531001121323/17490284929287180316";
	const SEARCH_USER_ITEMS_PATH: &'static str =
		"/$rpc/social.frontend.photos.data.v1.PhotosFeService/PhotosSearchUserItems";

	pub async fn spatula(&self) -> Option<String> {
		if let Some(s) = self.spatula_cache.read().await.clone() {
			return Some(s);
		}
		let secret = base64::engine::general_purpose::STANDARD
			.decode(&self.device.device_key_secret)
			.ok()?;
		if secret.is_empty() {
			return None;
		}
		let s = crate::droidguard::build_photos_spatula(
			&secret, self.device.kbwp_c, self.device.kbwp_d, &self.device.kbwp_f,
		);
		*self.spatula_cache.write().await = Some(s.clone());
		Some(s)
	},
	
	pub fn new(device: DeviceIdentity, access_token: String) -> Self {
		let http = Client::builder()
			.tcp_nodelay(true)
			.http2_adaptive_window(true)
			.http2_initial_stream_window_size(Some(4 * 1024 * 1024))
			.http2_initial_connection_window_size(Some(16 * 1024 * 1024))
			.build()
			.unwrap_or_else(|_| Client::new());
		let upload_http = Client::builder()
			.tcp_nodelay(true)
			.pool_max_idle_per_host(0)
			.http2_adaptive_window(true)
			.http2_initial_stream_window_size(Some(8 * 1024 * 1024))
			.http2_initial_connection_window_size(Some(32 * 1024 * 1024))
			.http2_max_frame_size(Some(65536))
			.build()
			.unwrap_or_else(|_| Client::new());
		let upload_http1 = Client::builder()
			.http1_only()
			.tcp_nodelay(true)
			.pool_max_idle_per_host(0)
			.build()
			.unwrap_or_else(|_| Client::new());
		let upload_http3 = Client::builder()
			.http3_prior_knowledge()
			// .http3_congestion_bbr()
			.http3_send_window(4 * 1024 * 1024)
			.http3_stream_receive_window(8 * 1024 * 1024)
			.http3_conn_receive_window(32 * 1024 * 1024)
			.http3_max_idle_timeout(Duration::from_secs(60))
			.pool_max_idle_per_host(0)
			.build()
			.ok();
		Self {
			http,
			upload_http,
			upload_http1,
			upload_http3,
			base_url: Self::PRODUCTION_HOST.to_string(),
			device,
			access_token,
		}
	}

	fn device_client_info(&self) -> DeviceClientInfoProto {
		DeviceClientInfoProto {
			serial: None,
			model: Some(self.device.model.clone()),
			manufacturer: Some(self.device.manufacturer.clone()),
			sdk_int: Some(self.device.sdk_int),
		}
	}

	pub async fn photos_get_g1_eligibility(&self, _account_id: i64) -> Result<G1Eligibility> {
		let request = PhotosGetG1EligibilityRequest {};
		match self.unary_path::<_, PhotosGetG1EligibilityResponse>(Self::G1_ELIGIBILITY_PATH, &request).await {
			Ok(response) => Ok(G1Eligibility::from_wrapper(response.eligibility.as_ref())),
			Err(primary_err) => {
				tracing::warn!(
					"PhotosGetG1Eligibility failed ({}), falling back to PhotosReadStorageQuota",
					primary_err
				);
				let quota_resp = self.photos_read_storage_quota().await?;
				Ok(G1Eligibility::from_wrapper(quota_resp.g1_eligibility.as_ref()))
			}
		}
	}

	pub async fn photos_read_storage_quota(&self) -> Result<PhotosReadStorageQuotaResponse> {
		let request = PhotosReadStorageQuotaRequest {
			mode: Some(2),
			include_g1_eligibility: Some(true),
		};
		self.unary_path(Self::READ_STORAGE_QUOTA_PATH, &request).await
	}

	async fn query_resume_offset(&self, resume_url: &str, file_size: i64) -> ResumeProbe {
		let resp = self
			.http
			.put(resume_url)
			.header("Authorization", format!("Bearer {}", self.access_token))
			.header("Content-Length", "0")
			.header("Content-Range", format!("bytes */{}", file_size))
			.header("X-Android-Package", "com.google.android.apps.photos")
			.header("X-Android-Cert", self.device.android_cert())
			.header("X-Goog-Spatula", spatula.as_deref().unwrap_or(""))
			.header("User-Agent", self.device.user_agent())
			.send()
			.await;

		let Ok(resp) = resp else {
			return ResumeProbe::Expired;
		};
		let status = resp.status();
		if status.as_u16() == 308 {
			let next_offset = resp
				.headers()
				.get("range")
				.and_then(|v| v.to_str().ok())
				.map(|s| parse_range_next_offset(s, file_size))
				.unwrap_or(0);
			return ResumeProbe::Offset(next_offset);
		}
		if status == StatusCode::OK || status == StatusCode::CREATED {
			if let Ok(token) = resp.bytes().await {
				if !token.is_empty() {
					return ResumeProbe::Completed(token);
				}
			}
		}
		ResumeProbe::Expired
	}

	pub async fn upload_local_file(
		&self,
		local_path: &Path,
		backup_quality: &str,
	) -> Result<UploadResult> {
		self.upload_local_file_resumable(
			local_path,
			backup_quality,
			"http3",
			None,
			None,
			Arc::new(AtomicBool::new(false)),
			|_, _| {},
			|_, _, _| {},
		)
		.await
	}

	pub async fn upload_local_file_with_progress<F>(
		&self,
		local_path: &Path,
		backup_quality: &str,
		on_progress: F,
	) -> Result<UploadResult>
	where
		F: Fn(&str, i64, i64) + Send + Sync + 'static,
	{
		self.upload_local_file_resumable(
			local_path,
			backup_quality,
			"http3",
			None,
			None,
			Arc::new(AtomicBool::new(false)),
			|_, _| {},
			on_progress,
		)
		.await
	}

	pub async fn upload_local_file_resumable<S, F>(
		&self,
		local_path: &Path,
		backup_quality: &str,
		upload_protocol: &str,
		existing_resume_url: Option<String>,
		cached_sha1_b64: Option<String>,
		cancelled: Arc<AtomicBool>,
		on_session: S,
		on_progress: F,
	) -> Result<UploadResult>
	where
		S: Fn(&str, &str) + Send + Sync + 'static,
		F: Fn(&str, i64, i64) + Send + Sync + 'static,
	{
		let on_progress: Arc<dyn Fn(&str, i64, i64) + Send + Sync> = Arc::new(on_progress);
		let meta = tokio::fs::metadata(local_path)
			.await
			.with_context(|| format!("Failed to read metadata for {}", local_path.display()))?;
		let file_size = meta.len() as i64;
		if file_size == 0 {
			anyhow::bail!("Cannot upload empty file {}", local_path.display());
		}

		let raw_name = local_path
			.file_name()
			.and_then(|n| n.to_str())
			.unwrap_or("upload.bin");
		let clean_name = sanitize_upload_filename(raw_name);
		let (mime_type, media_type) = detect_mime_and_type(local_path);

		let cached_sha1_bytes: Option<Vec<u8>> = cached_sha1_b64
			.as_deref()
			.and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
			.filter(|b| b.len() == 20);

		let (sha1_vec, sha1_b64, crc32c) = if let (Some(bytes), Some(b64), true) = (
			cached_sha1_bytes,
			cached_sha1_b64.as_ref(),
			existing_resume_url.is_some(),
		) {
			(bytes, b64.clone(), 0u32)
		} else {
			on_progress("hashing", 0, file_size);
			let (sha1, crc) = hash_file_streaming(
				local_path.to_path_buf(),
				file_size,
				Arc::clone(&cancelled),
				Arc::clone(&on_progress),
			)
			.await?;
			let b64 = base64::engine::general_purpose::STANDARD.encode(sha1);
			(sha1.to_vec(), b64, crc)
		};

		let storage_policy = match backup_quality {
			"storage_saver" => 1,
			_ => 2,
		};

		let mut resume_offset: i64 = 0;
		let mut already_uploaded_token: Option<Bytes> = None;
		let mut active_upload_url: Option<String> = None;

		if let Some(ref saved_url) = existing_resume_url {
			on_progress("initiating", 0, file_size);
			match self.query_resume_offset(saved_url, file_size).await {
				ResumeProbe::Completed(tok) => {
					already_uploaded_token = Some(tok);
					active_upload_url = Some(saved_url.clone());
				}
				ResumeProbe::Offset(off) => {
					resume_offset = off;
					active_upload_url = Some(saved_url.clone());
					if off > 0 {
						tracing::info!(
							"Resuming '{}' from byte offset {} / {}",
							clean_name,
							off,
							file_size
						);
					}
				}
				ResumeProbe::Expired => {
					tracing::info!("Saved resume session expired for '{}', starting fresh", clean_name);
				}
			}
		}

		let upload_url = match active_upload_url {
			Some(url) => url,
			None => {
				let init_proto = UploadSessionInitProto {
					upload_mode: Some(1),
					media_type: Some(media_type),
					source_type: Some(1),
					storage_policy: Some(storage_policy),
					width: None,
					height: None,
					file_size: Some(file_size),
					album_key: None,
				};

				on_progress("initiating", 0, file_size);
				let init_body = init_proto.encode_to_vec();
				let init_resp = self
					.http
					.post(Self::UPLOAD_BACKGROUND_URL)
					.header("Authorization", format!("Bearer {}", self.access_token))
					.header("Content-Type", "application/x-protobuf")
					.header("Content-Length", init_body.len().to_string())
					.header("X-Upload-Content-Length", file_size.to_string())
					.header("X-Goog-Hash", format!("sha1={}", sha1_b64))
					.header("X-Goog-Upload-File-Name", &clean_name)
					.header("X-Android-Package", "com.google.android.apps.photos")
					.header("X-Android-Cert", self.device.android_cert())
					.header("X-Goog-Spatula", spatula.as_deref().unwrap_or(""))
					.header("User-Agent", self.device.user_agent())
					.body(init_body)
					.send()
					.await
					.context("Upload session initiation request failed")?;

				let init_status = init_resp.status();
				let upload_location = init_resp
					.headers()
					.get("location")
					.and_then(|v| v.to_str().ok())
					.map(|s| s.to_string());
				if !init_status.is_success() {
					let body = init_resp.text().await.unwrap_or_default();
					anyhow::bail!(
						"Upload initiation failed (HTTP {}): {}",
						init_status,
						body.trim()
					);
				}
				let url = upload_location.context("Upload initiation missing Location header")?;
				on_session(&url, &sha1_b64);
				url
			}
		};

		let upload_token = match already_uploaded_token {
			Some(tok) => tok,
			None => {
				let send_put = |client: &Client, use_h3: bool, offset: i64| {
					let remaining = file_size - offset;
					let content_range =
						format!("bytes {}-{}/{}", offset, file_size - 1, file_size);
					let stream = PrefetchFileStream::spawn(
						local_path.to_path_buf(),
						offset,
						file_size,
						Arc::clone(&on_progress),
					);
					let mut req = client
						.put(&upload_url)
						.header("Authorization", format!("Bearer {}", self.access_token))
						.header("Content-Type", mime_type)
						.header("Content-Length", remaining.to_string())
						.header("Content-Range", &content_range)
						.header("X-Android-Package", "com.google.android.apps.photos")
						.header("X-Android-Cert", self.device.android_cert())
						.header("X-Goog-Spatula", spatula.as_deref().unwrap_or(""))
						.header("User-Agent", self.device.user_agent())
						.body(Body::wrap_stream(stream));
					if use_h3 {
						req = req.version(reqwest::Version::HTTP_3);
					}
					req.send()
				};

				on_progress("uploading", resume_offset, file_size);
				let mut completed_during_probe: Option<Bytes> = None;
				let mut put_resp_opt = None;

				if upload_protocol == "http3" {
					if let Some(ref h3_client) = self.upload_http3 {
						let mut current_offset = resume_offset;
						for attempt in 1..=3usize {
							match send_put(h3_client, true, current_offset).await {
								Ok(resp) if !resp.status().is_server_error() => {
									put_resp_opt = Some(resp);
									break;
								}
								Ok(resp) => {
									let status = resp.status();
									if cancelled.load(AtomicOrdering::Relaxed) {
										put_resp_opt = Some(resp);
										break;
									}
									if attempt < 3 {
										tracing::warn!(
											"HTTP/3 upload for '{}' returned HTTP {} (attempt {}/3), retrying in 30s...",
											clean_name,
											status,
											attempt
										);
									} else {
										tracing::warn!(
											"HTTP/3 upload for '{}' returned HTTP {} after 3 attempts, switching to HTTP/2 fallback",
											clean_name,
											status
										);
										break;
									}
								}
								Err(e) => {
									if cancelled.load(AtomicOrdering::Relaxed) {
										return Err(e).context("Upload bytes PUT request failed");
									}
									if attempt < 3 {
										tracing::warn!(
											"HTTP/3 upload failed for '{}' (attempt {}/3): {}. Retrying in 30s...",
											clean_name,
											attempt,
											e
										);
									} else {
										tracing::warn!(
											"HTTP/3 upload failed for '{}' after 3 attempts ({}), switching to HTTP/2 fallback",
											clean_name,
											e
										);
										break;
									}
								}
							}

							let wait_until = Instant::now() + Duration::from_secs(30);
							let mut last_secs = u64::MAX;
							while Instant::now() < wait_until {
								if cancelled.load(AtomicOrdering::Relaxed) {
									anyhow::bail!("Upload cancelled");
								}
								let rem = wait_until
									.saturating_duration_since(Instant::now())
									.as_secs()
									.saturating_add(1)
									.min(30);
								if rem != last_secs {
									last_secs = rem;
									let stage_msg = format!("retrying:{}/3:{}", attempt + 1, rem);
									on_progress(&stage_msg, current_offset, file_size);
								}
								tokio::time::sleep(Duration::from_millis(250)).await;
							}

							match self.query_resume_offset(&upload_url, file_size).await {
								ResumeProbe::Completed(tok) => {
									completed_during_probe = Some(tok);
									break;
								}
								ResumeProbe::Offset(off) => {
									current_offset = off;
									on_progress("uploading", current_offset, file_size);
								}
								ResumeProbe::Expired => {}
							}
						}

						if completed_during_probe.is_none() && put_resp_opt.is_none() {
							if cancelled.load(AtomicOrdering::Relaxed) {
								anyhow::bail!("Upload cancelled");
							}
							on_progress("fallback:http2", current_offset, file_size);
							match self.query_resume_offset(&upload_url, file_size).await {
								ResumeProbe::Completed(tok) => {
									completed_during_probe = Some(tok);
								}
								ResumeProbe::Offset(off) => {
									current_offset = off;
									on_progress("fallback:http2", current_offset, file_size);
								}
								ResumeProbe::Expired => {}
							}
							if completed_during_probe.is_none() {
								put_resp_opt = Some(
									send_put(&self.upload_http, false, current_offset)
										.await
										.context("Upload bytes PUT request failed")?,
								);
							}
						}
					} else {
						put_resp_opt = Some(
							send_put(&self.upload_http, false, resume_offset)
								.await
								.context("Upload bytes PUT request failed")?,
						);
					}
				} else if upload_protocol == "http1" {
					put_resp_opt = Some(
						send_put(&self.upload_http1, false, resume_offset)
							.await
							.context("Upload bytes PUT request failed")?,
					);
				} else {
					put_resp_opt = Some(
						send_put(&self.upload_http, false, resume_offset)
							.await
							.context("Upload bytes PUT request failed")?,
					);
				}

				if let Some(tok) = completed_during_probe {
					tok
				} else {
					let put_resp = put_resp_opt.context("Upload bytes PUT request failed")?;
					let put_version = put_resp.version();
					let put_status = put_resp.status();
					let tok = put_resp.bytes().await.context("Failed to read upload token")?;
					if !put_status.is_success() {
						let snippet = String::from_utf8_lossy(&tok);
						anyhow::bail!(
							"Upload bytes failed (HTTP {}): {}",
							put_status,
							snippet.trim()
						);
					}
					if tok.is_empty() {
						anyhow::bail!("Upload bytes returned empty upload token");
					}
					tracing::info!("Uploaded bytes for '{}' over {:?}", clean_name, put_version);
					tok
				}
			}
		};

		on_progress("committing", file_size, file_size);

		let now = crate::auth::android_auth::unix_now();
		let mtime_secs = std::fs::metadata(local_path)
			.ok()
			.and_then(|m| m.modified().ok())
			.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
			.map(|d| d.as_secs() as i64)
			.unwrap_or(now);

		let upload_resolution = match backup_quality {
			"storage_saver" => 2,
			_ => 1,
		};

		let blueprint = CreateMediaItemBlueprintProto {
			upload_token: Some(upload_token.to_vec()),
			filename: Some(clean_name.clone()),
			sha1_hash: Some(sha1_vec),
			creation_timestamp: Some(PhotosTimestampProto {
				seconds: Some(mtime_secs),
				nanos: Some(0),
			}),
			storage_policy: Some(storage_policy),
			media_mask: Some(MediaItemMaskProto::full()),
			upload_resolution: Some(upload_resolution),
			timezone_offset_minutes: Some(0),
			owner_package_name: Some("com.google.android.GoogleCamera".to_string()),
			date_added_timestamp: Some(PhotosTimestampProto {
				seconds: Some(now),
				nanos: Some(0),
			}),
			upload_origin: Some(1),
			crc32c: if crc32c != 0 { Some(crc32c) } else { None },
		};

		let commit_req = PhotosCreateMediaItemsRequest {
			items: vec![blueprint],
			device_info: Some(self.device_client_info()),
			capabilities: vec![1, 3],
		};

		let commit_resp: PhotosCreateMediaItemsResponse = self
			.unary_path(Self::CREATE_MEDIA_ITEMS_PATH, &commit_req)
			.await?;

		let first_res = commit_resp
			.results
			.first()
			.context("PhotosCreateMediaItems returned empty results")?;
		let created_proto = match first_res.item.as_ref() {
			Some(p) => p,
			None => {
				anyhow::bail!(
					"PhotosCreateMediaItems rejected item (status={:?}, reason={:?}, code={:?})",
					first_res.status,
					first_res.rejection_reason,
					first_res.field_5
				);
			}
		};

		let mut item = media_item_from_proto(created_proto, now)
			.context("PhotosCreateMediaItems returned item without media_key")?;
		if item.filename.is_none() {
			item.filename = Some(clean_name);
		}
		if item.size.is_none() {
			item.size = Some(file_size);
		}
		if item.dedup_key.is_none() {
			item.dedup_key = Some(sha1_b64.clone());
		}

		let media_key = item.media_key.clone().unwrap_or_else(|| item.id.clone());
		Ok(UploadResult {
			media_key,
			sha1_base64: sha1_b64,
			item,
		})
	}

	pub async fn photos_sync_user_media(
		&self,
		resume_token: Option<&str>,
		sync_token: Option<&str>,
	) -> Result<SyncPageResult> {
		let req = PhotosSyncUserMediaRequest {
			inner: Some(SyncUserMediaInnerRequest {
				media_mask: Some(MediaItemMaskProto::full()),
				collection_mask: Some(CollectionMaskProto::full()),
				resume_token: resume_token.map(String::from),
				sync_token: sync_token.map(String::from),
				sync_mode: Some(2),
			}),
		};
		let resp: PhotosSyncUserMediaResponse =
			self.unary_path(Self::SYNC_USER_MEDIA_PATH, &req).await?;
		let now = crate::auth::android_auth::unix_now();
		let Some(inner) = resp.inner else {
			return Ok(SyncPageResult {
				items: Vec::new(),
				collections: Vec::new(),
				next_resume_token: None,
				next_sync_token: None,
			});
		};
		let items = inner
			.items
			.iter()
			.filter_map(|p| media_item_from_proto(p, now))
			.collect();
		let collections = inner
			.collections
			.iter()
			.filter_map(|c| collection_from_proto(c, now))
			.collect();
		Ok(SyncPageResult {
			items,
			collections,
			next_resume_token: inner.next_resume_token.filter(|s| !s.is_empty()),
			next_sync_token: inner.next_sync_token.filter(|s| !s.is_empty()),
		})
	}

	pub async fn photos_set_favorite(&self, media_key: &str, favorite: bool) -> Result<()> {
		let req = PhotosSetFavoriteRequest {
			items: vec![FavoriteItemTargetProto {
				item_id: Some(MediaItemIdProto {
					media_key: Some(media_key.to_string()),
				}),
				media_key: Some(media_key.to_string()),
			}],
			state: Some(FavoriteStateProto {
				state: Some(if favorite { 1 } else { 2 }),
			}),
		};
		let _: PhotosSetFavoriteResponse = self.unary_path(Self::SET_FAVORITE_PATH, &req).await?;
		Ok(())
	}

	pub async fn photos_delete_items(&self, media_keys: &[String]) -> Result<()> {
		let req = PhotosDeleteItemsRequest {
			action: Some(1),
			item_keys: media_keys.to_vec(),
			source: Some(1),
		};
		let _: PhotosDeleteItemsResponse = self.unary_path(Self::DELETE_ITEMS_PATH, &req).await?;
		Ok(())
	}

	pub async fn photos_create_album(&self, title: &str) -> Result<String> {
		let now_ms = crate::auth::android_auth::unix_now() * 1000;
		let req = PhotosCreateAlbumRequest {
			title: Some(title.to_string()),
			timestamp_ms: Some(now_ms),
			create_mode: Some(2),
		};
		let resp: PhotosCreateAlbumResponse = self.unary_path(Self::CREATE_ALBUM_PATH, &req).await?;
		resp.collection_id
			.and_then(|c| c.media_key)
			.filter(|s| !s.is_empty())
			.ok_or_else(|| anyhow::anyhow!("PhotosCreateAlbum returned empty collection_id"))
	}

	pub async fn photos_read_collection_items(
		&self,
		collection_key: &str,
		resume_token: Option<&str>,
	) -> Result<(Option<Collection>, Vec<MediaItem>, Option<String>)> {
		let req = PhotosReadCollectionsByIdRequest {
			inner: Some(ReadCollectionsInnerRequest {
				targets: vec![ReadCollectionTargetProto {
					collection_id: Some(CollectionIdProto {
						media_key: Some(collection_key.to_string()),
					}),
					pagination: Some(ReadCollectionPaginationProto {
						max_items: Some(500),
						mode: Some(1),
					}),
				}],
				collection_mask: Some(CollectionMaskProto::full()),
				media_mask: Some(MediaItemMaskProto::full()),
				resume_token: resume_token.map(String::from),
			}),
		};
		let resp: PhotosReadCollectionsByIdResponse = self
			.unary_path(Self::READ_COLLECTIONS_BY_ID_PATH, &req)
			.await?;
		let now = crate::auth::android_auth::unix_now();
		let Some(inner) = resp.inner else {
			return Ok((None, Vec::new(), None));
		};
		let collection = inner
			.collections
			.first()
			.and_then(|c| collection_from_proto(c, now));
		let items = inner
			.items
			.iter()
			.filter_map(|p| media_item_from_proto(p, now))
			.collect();
		Ok((
			collection,
			items,
			inner.next_resume_token.filter(|s| !s.is_empty()),
		))
	}

	pub async fn photos_add_to_album(&self, album_key: &str, item_keys: &[String]) -> Result<()> {
		let req = PhotosAddToAlbumRequest {
			item_keys: item_keys.to_vec(),
			album_key: Some(album_key.to_string()),
		};
		let _: PhotosAddToAlbumResponse = self.unary_path(Self::ADD_TO_ALBUM_PATH, &req).await?;
		Ok(())
	}

	pub async fn photos_set_collection_cover(
		&self,
		collection_key: &str,
		cover_media_key: &str,
	) -> Result<()> {
		let req = PhotosSetCollectionCoverRequest {
			collection_key: Some(collection_key.to_string()),
			cover: Some(CollectionCoverTargetProto {
				item_id: Some(MediaItemIdProto {
					media_key: Some(cover_media_key.to_string()),
				}),
			}),
		};
		let _: PhotosSetCollectionCoverResponse = self
			.unary_path(Self::SET_COLLECTION_COVER_PATH, &req)
			.await?;
		Ok(())
	}

	pub async fn photos_set_collection_title(
		&self,
		collection_key: &str,
		title: &str,
	) -> Result<()> {
		let req = PhotosSetCollectionTitleRequest {
			collection_key: Some(collection_key.to_string()),
			title: Some(title.to_string()),
		};
		let _: PhotosSetCollectionTitleResponse = self
			.unary_path(Self::SET_COLLECTION_TITLE_PATH, &req)
			.await?;
		Ok(())
	}

	pub async fn photos_remove_collections(&self, collection_keys: &[String]) -> Result<()> {
		if collection_keys.is_empty() {
			return Ok(());
		}
		let req = PhotosRemoveCollectionsRequest {
			collection_keys: collection_keys.to_vec(),
		};
		let _: PhotosRemoveCollectionsResponse = self
			.unary_path(Self::REMOVE_COLLECTIONS_PATH, &req)
			.await?;
		Ok(())
	}

	pub async fn photos_set_item_date_time(
		&self,
		media_key: &str,
		timestamp_ms: i64,
		timezone_offset_min: i32,
	) -> Result<()> {
		let req = PhotosSetItemsDateTimeRequest {
			items: vec![SetItemDateTimeEntryProto {
				media_key: Some(media_key.to_string()),
				timestamp_ms: Some((timestamp_ms as f64) / 1000.0),
				timezone_offset_min: Some(timezone_offset_min * 60),
			}],
		};
		let _: PhotosSetItemsDateTimeResponse = self
			.unary_path(Self::SET_ITEMS_DATE_TIME_PATH, &req)
			.await?;
		Ok(())
	}

	pub async fn photos_search_user_items(&self, query: &str, limit: i32) -> Result<Vec<MediaItem>> {
		let req = PhotosSearchUserItemsRequest {
			search_query: Some(SearchQueryWrapperProto {
				query: Some(query.to_string()),
			}),
			max_results: Some(limit),
			query_text: Some(query.to_string()),
		};
		let resp: PhotosSearchUserItemsResponse =
			self.unary_path(Self::SEARCH_USER_ITEMS_PATH, &req).await?;
		let now = crate::auth::android_auth::unix_now();
		Ok(resp
			.items
			.iter()
			.filter_map(|p| media_item_from_proto(p, now))
			.collect())
	}

	pub async fn unary_path<M: Message, R: Message + Default>(
		&self,
		path: &str,
		request: &M,
	) -> Result<R> {
		let url = format!("{}{}", self.base_url, path);
		let body = request.encode_to_vec();

		let body_len = body.len();
		let resp = self
			.http
			.post(&url)
			.header("Content-Type", "application/x-protobuf")
			.header("Content-Length", body_len.to_string())
			.header("Accept", "application/x-protobuf")
			.header("Accept-Language", "en-US")
			.header("Authorization", format!("Bearer {}", self.access_token))
			.header("X-Android-Package", "com.google.android.apps.photos")
			.header("X-Android-Cert", self.device.android_cert())
			.header("X-Goog-Spatula", spatula.as_deref().unwrap_or(""))
			.header("User-Agent", self.device.user_agent())
			.body(body)
			.send()
			.await
			.context("Photos RPC HTTP request failed")?;

		let status = resp.status();
		let content_type = resp
			.headers()
			.get("content-type")
			.and_then(|v| v.to_str().ok())
			.unwrap_or("")
			.to_string();
		let bytes = resp.bytes().await.context("Failed to read Photos RPC response")?;

		if status != StatusCode::OK {
			if content_type.contains("application/x-protobuf") {
				if let Ok(rpc_err) = GoogleRpcStatus::decode(bytes.as_ref()) {
					let detail_summary: Vec<String> = rpc_err
						.details
						.iter()
						.map(|d| {
							let txt: String = d
								.value
								.iter()
								.map(|&b| if b >= 0x20 && b <= 0x7e { b as char } else { ' ' })
								.collect();
							format!("{} [{}]", d.type_url, txt.split_whitespace().collect::<Vec<_>>().join(" "))
						})
						.collect();
					if !detail_summary.is_empty() {
						anyhow::bail!(
							"Photos RPC error (HTTP {}, code {}): {} ({})",
							status,
							rpc_err.code,
							rpc_err.message,
							detail_summary.join("; ")
						);
					}
					anyhow::bail!(
						"Photos RPC error (HTTP {}, code {}): {}",
						status,
						rpc_err.code,
						rpc_err.message
					);
				}
			}
			let snippet = String::from_utf8_lossy(&bytes);
			let clean = snippet.trim();
			if clean.is_empty() {
				anyhow::bail!("Photos RPC returned HTTP {}", status);
			}
			anyhow::bail!("Photos RPC returned HTTP {}: {}", status, clean);
		}

		R::decode(bytes.as_ref()).context("Failed to decode Photos RPC protobuf response")
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_sha1_standard_vector() {
		let digest = sha1_bytes(b"abc");
		let hex: String = digest.iter().map(|b| format!("{:02x}", b)).collect();
		assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
	}

	#[test]
	fn test_g1_eligibility_response_decoding() {
		let resp_eligible = PhotosGetG1EligibilityResponse {
			eligibility: Some(G1EligibilityWrapper {
				status: Some(G1EligibilityStatus {
					eligible: Some(Vec::new()),
					ineligible: None,
				}),
			}),
		};
		let bytes = resp_eligible.encode_to_vec();
		let decoded = PhotosGetG1EligibilityResponse::decode(bytes.as_slice()).unwrap();
		assert_eq!(
			G1Eligibility::from_wrapper(decoded.eligibility.as_ref()),
			G1Eligibility::Allowed
		);

		let resp_dasher = PhotosGetG1EligibilityResponse {
			eligibility: Some(G1EligibilityWrapper {
				status: Some(G1EligibilityStatus {
					eligible: None,
					ineligible: Some(G1IneligibleReason {
						country_not_whitelisted: None,
						dasher_user: Some(Vec::new()),
						unicorn_account: None,
						family_plan_receiver: None,
						platform_incompatible: None,
						sponsored_membership: None,
						drive_subscriber: None,
						storage_upsell_onramp_missing: None,
						version_too_old: None,
						other: None,
					}),
				}),
			}),
		};
		let dasher_bytes = resp_dasher.encode_to_vec();
		let dasher_decoded = PhotosGetG1EligibilityResponse::decode(dasher_bytes.as_slice()).unwrap();
		assert_eq!(
			G1Eligibility::from_wrapper(dasher_decoded.eligibility.as_ref()),
			G1Eligibility::DasherRestricted
		);
	}

	#[test]
	fn test_google_rpc_status_decoding() {
		let err = GoogleRpcStatus {
			code: 7,
			message: "permission denied".to_string(),
			details: Vec::new(),
		};
		let bytes = err.encode_to_vec();
		let decoded = GoogleRpcStatus::decode(bytes.as_slice()).unwrap();
		assert_eq!(decoded.code, 7);
		assert_eq!(decoded.message, "permission denied");
	}
}
