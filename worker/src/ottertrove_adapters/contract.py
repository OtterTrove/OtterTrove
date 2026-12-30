"""Worker v2 request types. Schema generation and runtime use the same models."""

from typing import Annotated, Any, Literal, Union

from pydantic import (
    BaseModel,
    ConfigDict,
    Field,
    TypeAdapter,
    field_validator,
    model_validator,
)

from .context import ScopedCookie
from .registry import SOURCES


class Strict(BaseModel):
    model_config = ConfigDict(extra="forbid")


class Network(Strict):
    proxy: str | None = None
    timeout_seconds: int = Field(30, ge=1, le=180)
    cookies: dict[str, str] = Field(default_factory=dict)
    credential_source: str | None = None
    scoped_cookies: list[ScopedCookie] = Field(default_factory=list)
    ca_bundle: str | None = None
    disable_tls_verification: bool = False
    extra_requests: bool = False


class Identification(Strict):
    kind: Literal["normal", "fc2", "cid", "getchu", "gyutto", "unknown"]
    raw: str
    canonical: str
    dvd_ids: list[str] = Field(default_factory=list)
    cids: list[str] = Field(default_factory=list)
    aliases: list[str] = Field(default_factory=list)
    manual_locked: bool = False


class PingParams(Strict):
    validate_bundle: bool = False


class ScrapeParams(Strict):
    source: str = Field(json_schema_extra={"enum": list(SOURCES)})
    identifier: str = Field(min_length=1, max_length=100)
    identification: Identification | None = None
    settings: Network = Field(default_factory=Network)

    @field_validator("source")
    @classmethod
    def known_source(cls, value):
        if value not in SOURCES:
            raise ValueError("Unknown source")
        return value


class CoverParams(Strict):
    url: str
    ai_crop: bool = False
    settings: Network


class AssetParams(Strict):
    url: str
    staging_dir: str
    name: str
    poster: bool = False
    ai_crop: bool = False
    image_format: Literal["JPEG", "PNG", "WEBP"] = "JPEG"
    original_cache_name: str | None = None
    expected_original_sha256: str | None = None
    settings: Network = Field(default_factory=Network)


class Translation(Strict):
    engine: Literal["google", "baidu", "azure", "claude", "openai"] = "openai"
    endpoint: str
    model: str
    language: str
    fields: list[Literal["title", "plot"]] = Field(
        default_factory=lambda: ["title", "plot"]
    )
    proxy: str | None = None
    app_id: str | None = None
    region: str | None = None
    protected_terms: list[str] = Field(default_factory=list)
    timeout_seconds: int = Field(120, ge=1, le=180)


class TranslateParams(Strict):
    metadata: dict[str, Any]
    translation: Translation
    settings: Network = Field(default_factory=Network)
    credential: str | None = Field(None, max_length=4096, repr=False)


class Envelope(Strict):
    jsonrpc: Literal["2.0"]
    protocol_version: Literal[2]
    id: str = Field(min_length=1, max_length=128)
    deadline_ms: int = Field(gt=0)


class Ping(Envelope):
    method: Literal["ping"]
    params: PingParams = Field(default_factory=PingParams)


class ProxyTestParams(Strict):
    settings: Network


class ProxyTest(Envelope):
    method: Literal["test_proxy"]
    params: ProxyTestParams


class Scrape(Envelope):
    method: Literal["scrape"]
    params: ScrapeParams


class PreviewCover(Envelope):
    method: Literal["preview_cover"]
    params: CoverParams


class Asset(Envelope):
    method: Literal["asset"]
    params: AssetParams


class Translate(Envelope):
    method: Literal["translate"]
    params: TranslateParams


class VideoInfoParams(Strict):
    path: str = Field(min_length=1, max_length=32768)


class VideoInfo(Envelope):
    method: Literal["video_info"]
    params: VideoInfoParams


REQUEST = TypeAdapter(
    Annotated[
        Union[Ping, Scrape, Asset, Translate, ProxyTest, PreviewCover, VideoInfo],
        Field(discriminator="method"),
    ]
)


class Message(Envelope):
    method: str
    params: dict = Field(default_factory=dict)

    @model_validator(mode="after")
    def validate_operation(self):
        validated = REQUEST.validate_python(self.model_dump())
        self.params = validated.params.model_dump(mode="json")
        return self
