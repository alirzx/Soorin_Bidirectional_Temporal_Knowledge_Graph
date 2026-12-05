"""Optional, lazy, CPU-only cybersecurity NER enrichment.

Model: bnsapa/cybersecurity-ner (Apache-2.0, English DistilBERT).
Proposals are *not* authoritative identities or graph facts. No model download,
GPU allocation or third-party network calls happen at import/startup.
"""
from __future__ import annotations

from dataclasses import dataclass, field
import re
from numbers import Real
from typing import Any, Callable

from .ner import DisabledNer, NerProposal

DEFAULT_NER_MODEL = "bnsapa/cybersecurity-ner"
DEFAULT_NER_REVISION = "1ad52f1a7686a58da2a427c0706d8b868df47181"
DEFAULT_NER_MIN_SCORE = 0.80
# The reviewed model config publishes these labels without semantic
# definitions. Malware/vulnerability/indicator spans can only be represented
# as generic Indicator proposals in the current ontology, with source_label
# retained. Organization and System are ignored: mapping either to a trusted
# SOC type would invent semantics not supported by the model card.
LABEL_MAP = {
    "INDICATOR": "Indicator",
    "MALWARE": "Indicator",
    "VULNERABILITY": "Indicator",
}
UNSUPPORTED_SCRIPT_RE = re.compile(r"[\u0600-\u06ff\u0750-\u077f\u08a0-\u08ff]")


@dataclass(slots=True)
class CpuCyberNer:
    """Optional model enrichment for unstructured English SOC prose only.

    Install extras explicitly. Set local_files_only=True in operational mode.
    Inject a token classifier for fast offline tests. Model initialization is
    lazy; failures are visible and never silently trigger network downloads.
    """
    model: str = DEFAULT_NER_MODEL
    min_score: float = DEFAULT_NER_MIN_SCORE
    max_chars: int = 4000
    local_files_only: bool = True
    classifier: Callable[..., Any] | None = field(default=None, repr=False)
    model_revision: str = DEFAULT_NER_REVISION

    def __post_init__(self) -> None:
        if not 0.0 <= self.min_score <= 1.0:
            raise ValueError("NER min_score must be in [0, 1]")
        if not 1 <= self.max_chars <= 100000:
            raise ValueError("NER max_chars must be positive")

    def _load(self) -> Callable[..., Any]:
        if self.classifier is None:
            try:
                from transformers import AutoModelForTokenClassification, AutoTokenizer, pipeline
            except ImportError as exc:
                raise RuntimeError("CPU NER requires optional transformers and torch dependencies") from exc
            tokenizer = AutoTokenizer.from_pretrained(
                self.model, revision=self.model_revision, local_files_only=self.local_files_only,
                trust_remote_code=False,
            )
            model = AutoModelForTokenClassification.from_pretrained(
                self.model, revision=self.model_revision, local_files_only=self.local_files_only,
                trust_remote_code=False, use_safetensors=True,
            )
            self.classifier = pipeline(
                "token-classification", model=model, tokenizer=tokenizer,
                aggregation_strategy="none", device=-1,
            )
        return self.classifier

    def extract(self, text: str) -> list[NerProposal]:
        if not isinstance(text, str) or not text.strip():
            return []
        # This checkpoint is documented as English-only. Returning no proposal
        # is safer than attaching English-label semantics to Persian/Arabic.
        if UNSUPPORTED_SCRIPT_RE.search(text):
            return []
        classifier = self._load()
        # TokenClassificationPipeline handles model-length truncation internally;
        # transformers 4.51 does not accept a public `truncation` call argument.
        sample = text[:self.max_chars]
        rows = classifier(sample)
        if not isinstance(rows, list):
            raise ValueError("NER provider returned invalid result")
        proposals: dict[tuple[str, str, str], NerProposal] = {}
        spans = []
        last_end = 0
        for index, row in enumerate(rows):
            if not isinstance(row, dict):
                raise ValueError(f"NER provider row {index} is not an object")
            tag = str(row.get("entity_group", row.get("entity", ""))).upper()
            label = tag.removeprefix("B-").removeprefix("I-")
            score = row.get("score", 0.0)
            if isinstance(score, bool) or not isinstance(score, Real) or not 0 <= score <= 1:
                raise ValueError(f"NER provider row {index} has an invalid score")
            start, end = row.get("start"), row.get("end")
            if type(start) is not int or type(end) is not int or not 0 <= start < end <= len(sample):
                continue
            if start < last_end:
                # A non-monotone tokenizer response cannot establish independent spans.
                return []
            last_end = end
            if label not in LABEL_MAP or score < self.min_score:
                continue
            if spans:
                left, right, prior, confidence = spans[-1]
                gap = sample[right:start]
                if prior == label and not tag.startswith("B-") and (
                    start == right or gap == "-" or (tag.startswith("I-") and gap == " ")
                ):
                    spans[-1] = (left, end, label, min(confidence, float(score)))
                    continue
            spans.append((start, end, label, float(score)))
        for start, end, label, score in spans:
            # Drop partial words, including fragments at the input truncation boundary.
            if (start and text[start - 1].isalnum() and text[start].isalnum()) or (
                end < len(text) and text[end - 1].isalnum() and text[end].isalnum()
            ):
                continue
            value = sample[start:end].strip()
            if not any(char.isalnum() for char in value):
                continue
            kind = LABEL_MAP[label]
            proposal = NerProposal(kind, value, score, f"{self.model}@{self.model_revision}",
                                   source_label=label, review_required=True)
            key = kind, proposal.value.casefold(), label
            if key not in proposals or score > proposals[key].score:
                proposals[key] = proposal
        return sorted(proposals.values(), key=lambda item: (item.entity_type, item.value.casefold(), item.source_label or ""))
