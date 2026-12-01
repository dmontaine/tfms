# tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
# Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
# Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

"""A Python client for the tfmd HTTP API (v1).  Standard library only.

    from tfmd import Client, Conflict

    db = Client("/run/tfmd/tfmd.sock", token=os.environ["TFMD_TOKEN"])
    rec = db.get_record("main", "ORDERS", "O1")
    rec.set("STATUS", "SHIPPED")
    try:
        db.save_record("main", "ORDERS", rec)
    except Conflict as c:
        ...  # c.current and c.etag hold what is stored now
"""

from .client import (
    API_BASE,
    BatchResult,
    CallResult,
    Change,
    ChangePage,
    Client,
    Database,
    Delete,
    Deployed,
    Event,
    ExportIncomplete,
    FileInfo,
    Operation,
    Patch,
    Put,
    QueryResult,
    TxResult,
    Whoami,
)
from .errors import (
    ApiError,
    BadRequest,
    ChangesGap,
    Conflict,
    ConnectionFailed,
    DeployRejected,
    Forbidden,
    Gone,
    IdempotencyMismatch,
    LockTimeout,
    NotAcceptable,
    NotFound,
    OperationFinished,
    PermissionDenied,
    PreconditionRequired,
    QueryError,
    RateLimited,
    RecordExists,
    ServerError,
    StateConflict,
    TfmdError,
    Unauthorized,
    Unprocessable,
)
from .records import (
    Fields,
    Record,
    RecordPage,
    Written,
    check_fields,
)

__version__ = "1.0.0"

__all__ = [
    "API_BASE",
    "ApiError",
    "BadRequest",
    "BatchResult",
    "CallResult",
    "Change",
    "ChangePage",
    "ChangesGap",
    "Client",
    "ExportIncomplete",
    "Gone",
    "IdempotencyMismatch",
    "NotAcceptable",
    "Operation",
    "OperationFinished",
    "Patch",
    "Whoami",
    "Conflict",
    "ConnectionFailed",
    "Database",
    "Delete",
    "DeployRejected",
    "Deployed",
    "Event",
    "FileInfo",
    "Fields",
    "Forbidden",
    "LockTimeout",
    "NotFound",
    "PermissionDenied",
    "PreconditionRequired",
    "Put",
    "QueryError",
    "QueryResult",
    "RateLimited",
    "Record",
    "RecordExists",
    "RecordPage",
    "ServerError",
    "StateConflict",
    "TfmdError",
    "TxResult",
    "Unauthorized",
    "Unprocessable",
    "Written",
    "check_fields",
]
