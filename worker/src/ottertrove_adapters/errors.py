"""Provider failures understood by the worker protocol."""


class MovieNotFoundError(Exception):
    def __init__(self, source: str, identifier: str | None) -> None:
        self.source = source
        self.identifier = identifier
        super().__init__(f"No matching title from {source}")


class SiteBlocked(Exception):
    def __init__(self, message: str, response=None) -> None:
        self.response = response
        super().__init__(message)


class SitePermissionError(Exception):
    """The source requires an authenticated session."""


class CredentialError(Exception):
    """The source did not accept the supplied credentials."""
