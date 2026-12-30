"""Infer identifiers for adapter calls without an explicit identifier type."""

import re

_CATALOG_ID = re.compile(
    r"[a-z0-9]{7,19}"
    r"|h_[0-9]{3,4}[a-z]{1,10}[0-9]{2,5}[a-z0-9]{0,8}"
    r"|[0-9]{3}_[0-9]{4,5}"
    r"|402[a-z]{3,6}[0-9]*_[a-z]{3,8}[0-9]{5,6}"
    r"|h_[0-9]{3,4}wvr[0-9]\w[0-9]{4,5}[a-z0-9]{0,8}"
)
_STUDIO_SERIAL = re.compile(r"([a-z]+)([0-9]+)")


def split_identifier(identifier: str) -> tuple[str | None, str | None]:
    """Return a DVD ID candidate and the original catalog ID, when applicable."""
    if not _CATALOG_ID.fullmatch(identifier):
        return identifier, None
    if match := _STUDIO_SERIAL.fullmatch(identifier):
        studio, number = match.groups()
        return f"{studio.upper()}-{number.lstrip('0').zfill(3)}", identifier
    return None, identifier
