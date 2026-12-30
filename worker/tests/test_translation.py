import hashlib
import json

import pytest
import requests

from ottertrove_adapters.context import ACTIVE, Context
from ottertrove_adapters.translation import LANGUAGES, chunks, translate


@pytest.mark.parametrize("engine", ["google", "baidu", "azure", "claude", "openai"])
def test_each_engine_protocol_preserves_names_and_has_independent_network(
    engine, monkeypatch
):
    calls = []

    def request(client, method, url, **kwargs):
        assert not client.trust_env
        assert client.proxies == {}
        assert kwargs["timeout"] == 120
        if engine == "google":
            text = kwargs["params"]["q"]
        elif engine == "baidu":
            form = kwargs["data"]
            text = form["q"]
            assert (
                form["sign"]
                == hashlib.md5(
                    ("appid" + text + form["salt"] + "fixture-key").encode()
                ).hexdigest()
            )
        elif engine == "azure":
            text = kwargs["json"][0]["Text"]
            assert kwargs["headers"]["Ocp-Apim-Subscription-Key"] == "fixture-key"
            assert kwargs["headers"]["Ocp-Apim-Subscription-Region"] == "region"
        else:
            text = kwargs["json"]["messages"][-1]["content"]
            assert kwargs["json"]["model"] == "configured-model"
            if engine == "claude":
                assert kwargs["headers"]["x-api-key"] == "fixture-key"
            else:
                assert kwargs["headers"]["Authorization"] == "Bearer fixture-key"
        calls.append((method, url))
        result = "Translated " + text
        data = {
            "google": {"sentences": [{"trans": result}]},
            "baidu": {"trans_result": [{"dst": result}]},
            "azure": [{"translations": [{"text": result}]}],
            "claude": {"content": [{"type": "text", "text": result}]},
            "openai": {"choices": [{"message": {"content": result}}]},
        }[engine]
        response = requests.Response()
        response.status_code = 200
        response.url = url
        response._content = json.dumps(data).encode()
        return response

    monkeypatch.setattr(requests.Session, "request", request)
    token = ACTIVE.set(Context(proxy="http://source-only.invalid", timeout_seconds=180))
    try:
        original = {"title": "瀨川 のおはよう ABC-123", "plot": "", "actress": ["瀨川"]}
        result = translate(
            {
                "metadata": original,
                "credential": "fixture-key",
                "translation": {
                    "engine": engine,
                    "endpoint": "https://fixture.test/v1",
                    "model": "configured-model",
                    "language": "zh_CN",
                    "app_id": "appid",
                    "region": "region",
                },
            }
        )
    finally:
        ACTIVE.reset(token)
    assert result["original"]["title"] == original["title"]
    assert "瀨川" in result["translated"]["title"]
    assert "ABC-123" in result["translated"]["title"]
    assert "__OTTERTROVE_NAME_" not in result["translated"]["title"]
    assert "plot" not in result["translated"]
    assert len(calls) == 1


@pytest.mark.parametrize("language", list(LANGUAGES))
def test_seven_target_languages_use_explicit_google_language_mapping(
    language, monkeypatch
):
    def request(client, method, url, **kwargs):
        assert kwargs["params"]["tl"] == LANGUAGES[language][2]
        response = requests.Response()
        response.status_code = 200
        response._content = b'{"sentences":[{"trans":"result"}]}'
        return response

    monkeypatch.setattr(requests.Session, "request", request)
    token = ACTIVE.set(Context())
    try:
        assert (
            translate(
                {
                    "metadata": {"title": "Hello"},
                    "translation": {
                        "engine": "google",
                        "endpoint": "https://fixture.test",
                        "language": language,
                        "fields": ["title"],
                    },
                }
            )["language"]
            == language
        )
    finally:
        ACTIVE.reset(token)


def test_empty_and_same_language_skip_network_and_keep_names_during_script_conversion(
    monkeypatch,
):
    monkeypatch.setattr(
        requests.Session,
        "request",
        lambda *a, **kw: pytest.fail("Unexpected translation request"),
    )
    token = ACTIVE.set(Context())
    try:
        result = translate(
            {
                "metadata": {"title": "瀨川 的故事", "plot": "", "actress": ["瀨川"]},
                "translation": {
                    "engine": "google",
                    "endpoint": "https://fixture.test",
                    "language": "zh_CN",
                },
            }
        )
        assert result["skipped"] == ["title"]
        assert result["translated"]["title"] == "瀨川 的故事"
    finally:
        ACTIVE.reset(token)


@pytest.mark.parametrize("failure", ["rate_limit", "bad_shape", "lost_token"])
def test_remote_errors_and_damaged_protected_names_fail_without_replacing_original(
    failure, monkeypatch
):
    def request(*args, **kwargs):
        response = requests.Response()
        response.status_code = 429 if failure == "rate_limit" else 200
        data = (
            {}
            if failure == "bad_shape"
            else {"sentences": [{"trans": "names removed"}]}
        )
        response._content = json.dumps(data).encode()
        return response

    monkeypatch.setattr(requests.Session, "request", request)
    token = ACTIVE.set(Context())
    try:
        original = {"title": "Hello ABC-123"}
        with pytest.raises((requests.HTTPError, KeyError, ValueError)):
            translate(
                {
                    "metadata": original,
                    "translation": {
                        "engine": "google",
                        "endpoint": "https://fixture.test",
                        "language": "en",
                    },
                }
            )
        assert original == {"title": "Hello ABC-123"}
    finally:
        ACTIVE.reset(token)


def test_chunking_never_splits_a_protected_name():
    text = "x" * 3995 + "__OTTERTROVE_NAME_0__" + "y" * 5000
    pieces = chunks(text)
    assert "".join(pieces) == text
    assert any("__OTTERTROVE_NAME_0__" in piece for piece in pieces)
    assert all(len(piece) <= 4000 for piece in pieces)
