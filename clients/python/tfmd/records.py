# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""The record as the v1 API shows and takes it, and helpers for it.

A record is ``{"id", "etag", "fields", "masked", "invalid"}``.  ``fields`` is an object by field
NAME (the spelling the catalog stores).  A value is text; a list field is a list of text; a group
is a list of row objects (each member a key).  Every described field is present: an empty single
value is ``""`` and an empty list is ``[]``.  ``masked`` names the fields shown as ``"***"`` (the
caller may not decrypt them); ``invalid`` holds the original text of a stored value that does not
fit its type (the value itself is shown as ``None``).

``Record.fields`` is the object itself, so ``rec.fields["STATUS"]`` and ``rec.get("STATUS")`` are the
same thing.  With the raw view (``raw=True``) ``fields`` is the positional list instead; the name
helpers then raise ``TypeError``.
"""

from __future__ import annotations

import copy as _copy
from collections.abc import Iterator, Mapping, Sequence
from dataclasses import dataclass, field as _dc_field
from typing import Any

__all__ = [
    "Fields",
    "Record",
    "Written",
    "RecordPage",
    "check_fields",
]

# The wire shape of ``fields``: {NAME: text | None | [text] | [{member: text | [text]}]}.
Fields = dict[str, Any]


def _check_text(where: str, v: Any) -> None:
    if v is None or isinstance(v, str):
        return
    raise TypeError(f"{where}: a value is text (str) or None, not {type(v).__name__}; convert it yourself")


def _check_value(name: str, v: Any) -> Any:
    if v is None or isinstance(v, str):
        return v
    if isinstance(v, (bytes, bytearray, Mapping)) or not isinstance(v, Sequence):
        raise TypeError(f"field {name}: a value is text, a list of text or a list of row objects, not {type(v).__name__}")
    out: list[Any] = []
    for i, x in enumerate(v, 1):
        if x is None or isinstance(x, str):
            out.append(x)
        elif isinstance(x, Mapping):
            row: dict[str, Any] = {}
            for k, m in x.items():
                if not isinstance(k, str) or not k:
                    raise TypeError(f"field {name} row {i}: a member name is a non-empty str")
                if isinstance(m, (list, tuple)):
                    for e in m:
                        _check_text(f"field {name} row {i} member {k}", e)
                    row[k] = list(m)
                else:
                    _check_text(f"field {name} row {i} member {k}", m)
                    row[k] = m
            out.append(row)
        else:
            raise TypeError(f"field {name} item {i}: text or a row object, not {type(x).__name__}")
    return out


def check_fields(fields: Any) -> Fields:
    """Validate (and copy) a ``fields`` object: names to text, a list of text, or a list of rows.

    Raises TypeError / ValueError naming the first fault.  The server checks too (``422``); this
    just fails before the request, with a plain message.  Numbers, dates and booleans are refused:
    convert them yourself, so the text that is stored is the text you chose.
    """
    if not isinstance(fields, Mapping):
        raise TypeError(f"fields is an object of field names to values, not {type(fields).__name__}")
    out: Fields = {}
    for name, v in fields.items():
        if not isinstance(name, str) or not name:
            raise ValueError("a field name is a non-empty str")
        out[name] = _check_value(name, v)
    return out


@dataclass
class Record:
    """A record: its id, its fields by name, and (when it came from the server) its ETag - the
    token to pass as ``if_match`` when you save it back."""

    id: str
    fields: Any
    etag: str | None = None
    masked: list[Any] = _dc_field(default_factory=list)
    invalid: dict[str, Any] = _dc_field(default_factory=dict)

    # ---- construction -------------------------------------------------------------------
    @classmethod
    def of(cls, id: str, fields: Mapping[str, Any] | None = None, *, etag: str | None = None) -> "Record":
        """``Record.of("C1", {"NAME": "Acme", "TAGS": ["red", "blue"]})``."""
        return cls(id, check_fields(fields or {}), etag)

    @classmethod
    def from_json(cls, data: Mapping[str, Any], *, etag: str | None = None) -> "Record":
        fields = data.get("fields")
        if not isinstance(fields, (dict, list)):
            raise ValueError("a record needs a 'fields' member")
        e = data.get("etag", etag)
        masked = data.get("masked")
        invalid = data.get("invalid")
        return cls(
            str(data.get("id", "")),
            fields,
            e if isinstance(e, str) else etag,
            list(masked) if isinstance(masked, list) else [],
            dict(invalid) if isinstance(invalid, dict) else {},
        )

    def to_json(self) -> dict[str, Any]:
        d: dict[str, Any] = {"id": self.id, "etag": self.etag, "fields": self.fields, "masked": self.masked, "invalid": self.invalid}
        return d

    # ---- reading ------------------------------------------------------------------------
    def _named(self) -> dict[str, Any]:
        if not isinstance(self.fields, dict):
            raise TypeError("this record is in the raw view: its fields are positional")
        return self.fields

    def __len__(self) -> int:
        return len(self.fields)

    def __contains__(self, name: object) -> bool:
        return isinstance(self.fields, dict) and name in self.fields

    def get(self, name: str, default: Any = "") -> Any:
        """The field ``name`` (text, a list, or a list of rows), or ``default`` when it is absent."""
        return self._named().get(name, default)

    def values(self, name: str) -> list[Any]:
        """The field as a list: ``[text]`` for a single value (``[]`` when empty), the list as it is."""
        v = self._named().get(name)
        if v is None or v == "":
            return []
        return list(v) if isinstance(v, list) else [v]

    def rows(self, name: str) -> list[dict[str, Any]]:
        """The rows of a group (a list of objects), or ``[]``."""
        v = self._named().get(name)
        return [r for r in v if isinstance(r, dict)] if isinstance(v, list) else []

    def is_masked(self, name: str) -> bool:
        return name in self.masked

    # ---- changing (returns self, so calls chain) ------------------------------------------
    def set(self, name: str, value: Any) -> "Record":
        """Set field ``name`` to text, a list of text or a list of rows."""
        self._named()[name] = _check_value(name, value)
        return self

    def append(self, name: str, text: str) -> "Record":
        """Add a text to the list field ``name`` (an empty single value becomes a list of one)."""
        _check_text(name, text)
        f = self._named()
        cur = f.get(name)
        if cur is None or cur == "":
            f[name] = [text]
        elif isinstance(cur, list):
            cur.append(text)
        else:
            f[name] = [cur, text]
        return self

    def copy(self) -> "Record":
        return Record(self.id, _copy.deepcopy(self.fields), self.etag, list(self.masked), dict(self.invalid))


@dataclass(frozen=True)
class Written:
    """The answer to a write: the record id, its new ETag, whether it was created (201), and the
    stored record as the server shows it."""

    id: str
    etag: str
    created: bool
    record: Record | None = None


@dataclass
class RecordPage:
    """One page of records in id order.  ``next`` is the opaque cursor to pass as ``cursor`` for the
    following page, or None at the end."""

    records: list[Record] = _dc_field(default_factory=list)
    next: str | None = None

    def __iter__(self) -> Iterator[Record]:
        return iter(self.records)

    def __len__(self) -> int:
        return len(self.records)
