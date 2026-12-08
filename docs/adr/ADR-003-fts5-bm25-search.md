# ADR-003: FTS5 BM25 for v1, sqlite-vec for v2

**Status:** Accepted
**Date:** 2026-12-01
**Decision:** Use SQLite FTS5 with BM25 ranking for v1 search. Plan sqlite-vec + sqlite-lembed for v2 semantic search.

## Context

Skill discovery needs to match user intent ("build a landing page") to skill metadata ("frontend design, React components, UI"). Options evaluated:

| Approach | Quality | Speed | Dependencies |
|----------|---------|-------|-------------|
| FTS5 + BM25 | Good (keyword + ranking) | <1ms | stdlib |
| sqlite-vec + sqlite-lembed | Best (semantic) | ~5ms | 2 native extensions + 25MB model |
| Sentence-transformers | Best | ~50ms | PyTorch (heavy) |
| OpenAI embeddings | Best | ~200ms | API key, network, cost |

## Decision

**v1: FTS5 + BM25.** Zero dependencies beyond SQLite. BM25 ranks by term frequency and document length — same algorithm as Elasticsearch. For <5,000 skills, this is fast and accurate enough.

**v2: Model2Vec distillation + BM25 hybrid (MWG-inspired).** ~~sqlite-vec + sqlite-lembed~~ (superseded 2026-12-07). Instead, follow Google's Modern Web Guidance architecture:
1. One-time Gemini API call per skill at `add` time → 256-dim Int8 embedding stored in SQLite
2. Distill word-level vocabulary table from all stored embeddings (retrain on `update`, ~1s for 5000 skills)
3. At search time: tokenize query → word-lookup → weighted sum → dot product + BM25 → Reciprocal Rank Fusion
4. Zero runtime model, zero API calls, sub-millisecond search. 5000 skills = ~1.25MB vectors.

## Rationale

The intent-matching gap ("make my site pretty" → "frontend design") is mitigated in v1 by rich trigger phrases extracted from SKILL.md "When to Use" sections. Each skill stores multiple phrasings of when it applies. BM25 searches across name + description + tags + triggers.

For v2, MWG (GoogleChrome/modern-web-guidance, 12.7K★) proved that Model2Vec distillation gives semantic-quality matching at BM25 speed with zero runtime dependencies. Their approach: embed guides with Gemini, distill to a static word-vector lookup table, combine dense search with BM25 via Reciprocal Rank Fusion. This replaces our original sqlite-vec + sqlite-lembed plan — no native C extensions, no 25MB model download, no platform compatibility risk.

## Consequences

- v1 may miss some semantic matches — mitigated by rich trigger phrases
- v2 needs one Gemini API call per skill at add-time (free tier: 1500 req/day)
- v2 vocabulary table needs periodic retraining when skills change (~1s locally)
- v2 has zero runtime dependencies — pure arithmetic, no native extensions

## References

- GoogleChrome/modern-web-guidance: `gen/query-words.i8`, `guide-chunks.i8` (Int8 quantized Model2Vec)
- Model2Vec paper: static word embeddings distilled from large language model embeddings
- Reciprocal Rank Fusion (RRF): `1/(k+rank)` merge of dense and BM25 results

[claude-code/opus-4.6 · 2026-12-01] | [updated: claude-code/opus-4.6 · 2026-12-07]
