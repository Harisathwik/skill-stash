use anyhow::Context;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

const OLLAMA_URL_ENV: &str = "SKILL_STASH_OLLAMA_URL";
const DEFAULT_OLLAMA_URL: &str = "http://localhost:11434";
const EMBED_MODEL: &str = "all-minilm";
const HASH_DIM: usize = 768;

pub async fn embed_text(text: &str) -> anyhow::Result<Vec<f32>> {
    let url = std::env::var(OLLAMA_URL_ENV).unwrap_or_else(|_| DEFAULT_OLLAMA_URL.to_string());
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;
    let resp = client
        .post(format!("{url}/api/embed"))
        .json(&serde_json::json!({ "model": EMBED_MODEL, "input": text }))
        .send()
        .await
        .context("Ollama embed request failed")?;
    if !resp.status().is_success() {
        anyhow::bail!("Ollama HTTP {}", resp.status());
    }
    let body: serde_json::Value = resp.json().await?;
    let arr = body["embeddings"][0]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("bad embedding response format"))?;
    Ok(arr
        .iter()
        .map(|v| v.as_f64().unwrap_or(0.0) as f32)
        .collect())
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let norm_a: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let norm_b: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm_a == 0.0 || norm_b == 0.0 {
        return 0.0;
    }
    dot / (norm_a * norm_b)
}

pub fn embedding_to_bytes(embedding: &[f32]) -> Vec<u8> {
    embedding.iter().flat_map(|f| f.to_le_bytes()).collect()
}

pub fn bytes_to_embedding(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect()
}

/// Local hash-based embedding — always works, no network, no GPU.
/// Less accurate than neural embeddings but ensures every skill is searchable.
pub fn hash_embed(text: &str) -> Vec<f32> {
    let mut vec = vec![0.0f32; HASH_DIM];
    for word in text.to_lowercase().split_whitespace() {
        let mut h = DefaultHasher::new();
        word.hash(&mut h);
        let hash = h.finish();
        let idx = (hash % HASH_DIM as u64) as usize;
        let sign = if (hash >> 10) & 1 == 0 { 1.0 } else { -1.0 };
        vec[idx] += sign;
    }
    let norm: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut vec {
            *x /= norm;
        }
    }
    vec
}

/// Embed text: try Ollama first, fall back to local hash embedding.
/// Every skill always gets an embedding — no silent failures.
pub async fn embed_text_with_fallback(text: &str) -> Vec<f32> {
    match embed_text(text).await {
        Ok(emb) => emb,
        Err(_) => hash_embed(text),
    }
}

/// Build the text to embed for a skill: name + description + tags + triggers
pub fn skill_embed_text(
    name: &str,
    description: &str,
    tags: Option<&str>,
    triggers: Option<&str>,
) -> String {
    let mut parts = vec![name.to_string(), description.to_string()];
    if let Some(t) = tags {
        parts.push(t.replace(',', " "));
    }
    if let Some(t) = triggers {
        parts.push(t.to_string());
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cosine_similarity() {
        let a = vec![1.0, 0.0, 0.0];
        let b = vec![1.0, 0.0, 0.0];
        assert!((cosine_similarity(&a, &b) - 1.0).abs() < 1e-6);

        let c = vec![0.0, 1.0, 0.0];
        assert!(cosine_similarity(&a, &c).abs() < 1e-6);

        assert_eq!(cosine_similarity(&[], &[]), 0.0);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), 0.0);
    }

    #[test]
    fn test_embedding_roundtrip() {
        let emb = vec![0.1f32, -0.5, 1.0, 0.0];
        let bytes = embedding_to_bytes(&emb);
        let back = bytes_to_embedding(&bytes);
        assert_eq!(emb, back);
    }

    #[test]
    fn test_skill_embed_text() {
        let text = skill_embed_text(
            "debug",
            "Find bugs",
            Some("rust,testing"),
            Some("when tests fail"),
        );
        assert!(text.contains("debug"));
        assert!(text.contains("Find bugs"));
        assert!(text.contains("rust testing"));
        assert!(text.contains("when tests fail"));
    }
}
