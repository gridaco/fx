"""Grida FX: author nodes and workflows in Python, and drive the grida-fx engine.

- :func:`node` declares a node type over a body taking ``ctx``; its :class:`NodeSpec` becomes the
  protocol's type spec (``spec/protocol.md`` section 4) when the engine runs ``describe``.
- :class:`Workflow`, :class:`Group` and :class:`StepRef` build a workflow document in code
  (``fx: workflow/v1``), as a builder returns it to the engine's ``build``.
- :class:`Ctx` is what a body receives when the engine runs it (section 8); :func:`tool`,
  :class:`ToolReply`, :class:`Tool`, :class:`ToolResult` and :class:`ToolInvocationError` declare
  an agent's tools; :class:`NodeFailure` fails a node on purpose; the engine's refusals reach a
  body as :class:`EngineError` subclasses.
- :func:`plan`, :func:`plan_async`, :func:`run` and :func:`run_async` drive the ``grida-fx``
  binary (:mod:`grida.fx._api`); a :class:`RunResult` names each failed instance's
  :class:`Failure`.
- ``run(..., stand_in=answer)`` answers a run's paid calls offline with a function of one
  :class:`StandInCall` (spec/protocol.md section 5.7), which returns an :class:`Answer` or
  :data:`DECLINE`, or raises :class:`CallRefused` or :class:`CallFailed`
  (:mod:`grida.fx._stand_in`).
- :func:`adapter` declares a project adapter (spec/adapters.md section 9): ``send``, ``submit``
  and ``collect`` take an :class:`AdapterCall` and return its outcome, :class:`Answered`,
  :class:`NotReceived`, :class:`Refused`, :class:`Failed`, :class:`Accepted`,
  :class:`Uncertain`, :class:`Ended` or :class:`Unreachable`; ``call.fetch`` returns a
  :class:`FetchResponse` or raises :class:`FetchError` (:mod:`grida.fx._adapter`).
- :mod:`grida.fx.std` holds the Python bodies of the standard node types.

``python -P -m grida.fx.host`` is the node host the engine starts (:mod:`grida.fx.host`);
``python -m grida.fx <verb>`` runs the engine.
"""

from grida.fx._adapter import (
    Accepted,
    Adapter,
    AdapterCall,
    AdapterDiagnostic,
    AdapterFile,
    AdapterRoute,
    Answered,
    Ended,
    Failed,
    FetchError,
    FetchResponse,
    NotReceived,
    Refused,
    Uncertain,
    Unreachable,
    adapter,
)
from grida.fx._agent import Agent, Tool, ToolInvocationError, ToolReply, ToolResult, tool
from grida.fx._api import (
    Failure,
    FxError,
    Plan,
    PlanProblem,
    PlanRefused,
    RunResult,
    plan,
    plan_async,
    rerun,
    rerun_async,
    resume,
    resume_async,
    run,
    run_async,
)
from grida.fx._builder import Group, StepRef, Workflow
from grida.fx._control import (
    RunControlError,
    RunControlResult,
    cancel,
    cancel_async,
    inspect_control,
    inspect_control_async,
    pause,
    pause_async,
)
from grida.fx._ctx import CallResult, Ctx, InputFile, Output
from grida.fx._errors import (
    CallFailed,
    CallRefused,
    CapabilityError,
    CeilingExceeded,
    EngineError,
    NodeFailure,
)
from grida.fx._file_access import (
    FileAccessError,
    FileDescriptor,
    FileResolution,
    list_files,
    list_files_async,
    resolve_file,
    resolve_file_async,
)
from grida.fx._record import (
    RunAttempt,
    RunExportError,
    RunHistory,
    RunObservationError,
    RunRecord,
    load_run,
    load_run_async,
    run_history,
    run_history_async,
)
from grida.fx._runs import (
    RunEntry,
    RunRemoval,
    RunRemovalEntry,
    RunRemovalError,
    list_runs,
    list_runs_async,
    remove_runs,
    remove_runs_async,
)
from grida.fx._spec import NodeSpec, PortSpec, SpecError, node, param, spec_of
from grida.fx._stand_in import DECLINE, Answer, StandInCall
from grida.fx._waiting import (
    AnswerError,
    inspect_requests,
    inspect_requests_async,
    list_requests,
    list_requests_async,
    respond,
    respond_async,
)

__all__ = [
    "DECLINE",
    "Accepted",
    "Adapter",
    "AdapterCall",
    "AdapterDiagnostic",
    "AdapterFile",
    "AdapterRoute",
    "Agent",
    "Answer",
    "AnswerError",
    "Answered",
    "CallFailed",
    "CallRefused",
    "CallResult",
    "CapabilityError",
    "CeilingExceeded",
    "Ctx",
    "Ended",
    "EngineError",
    "Failed",
    "Failure",
    "FileAccessError",
    "FileDescriptor",
    "FileResolution",
    "FetchError",
    "FetchResponse",
    "FxError",
    "Group",
    "InputFile",
    "NodeFailure",
    "NodeSpec",
    "NotReceived",
    "Output",
    "Plan",
    "PlanProblem",
    "PlanRefused",
    "PortSpec",
    "Refused",
    "RunAttempt",
    "RunHistory",
    "RunResult",
    "RunRecord",
    "RunObservationError",
    "RunExportError",
    "RunControlError",
    "RunControlResult",
    "RunEntry",
    "RunRemoval",
    "RunRemovalEntry",
    "RunRemovalError",
    "SpecError",
    "StandInCall",
    "StepRef",
    "Tool",
    "ToolInvocationError",
    "ToolReply",
    "ToolResult",
    "Uncertain",
    "Unreachable",
    "Workflow",
    "adapter",
    "cancel",
    "cancel_async",
    "inspect_control",
    "inspect_control_async",
    "list_runs",
    "inspect_requests",
    "inspect_requests_async",
    "list_requests",
    "list_requests_async",
    "list_runs_async",
    "list_files",
    "list_files_async",
    "load_run",
    "load_run_async",
    "node",
    "param",
    "pause",
    "pause_async",
    "plan",
    "plan_async",
    "remove_runs",
    "remove_runs_async",
    "resolve_file",
    "resolve_file_async",
    "respond",
    "respond_async",
    "rerun",
    "rerun_async",
    "resume",
    "resume_async",
    "run",
    "run_async",
    "run_history",
    "run_history_async",
    "spec_of",
    "tool",
]
