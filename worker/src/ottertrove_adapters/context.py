import time
from contextvars import ContextVar

from pydantic import BaseModel, ConfigDict, Field


class ScopedCookie(BaseModel):
    name: str
    value: str = Field(repr=False)
    domain: str
    host_only: bool
    path: str
    secure: bool
    expires: int | None = None


class Context(BaseModel):
    model_config = ConfigDict(extra="ignore")
    proxy: str | None = None
    timeout_seconds: int = Field(30, ge=1, le=180)
    cookies: dict[str, str] = Field(default_factory=dict)
    credential_source: str | None = None
    scoped_cookies: list[ScopedCookie] = Field(default_factory=list)
    ca_bundle: str | None = None
    disable_tls_verification: bool = False
    extra_requests: bool = False
    deadline_ms: int | None = None

    def tls_verify(self) -> bool | str:
        if self.disable_tls_verification:
            return False
        return self.ca_bundle or True

    def remaining_timeout(self):
        if self.deadline_ms is None:
            return float(self.timeout_seconds)
        remaining = self.deadline_ms / 1000 - time.time()
        if remaining <= 0:
            raise TimeoutError("Worker deadline exceeded")
        return min(float(self.timeout_seconds), remaining)


ACTIVE: ContextVar[Context] = ContextVar("adapter_context")


def context() -> Context:
    return ACTIVE.get()
