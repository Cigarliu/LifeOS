//! A single synchronous OCR model. Pause the automatic worker between
//! detector stages and recognition lines, never inside a kernel or on the
//! capture / UI thread. Use exactly the same inputs and CPU kernels.
#[cfg(any(windows, test))]
use crate::budget;
use lifeos::Res;
use qppocr_core::{
    device::{
        CpuContext, DeviceContext, DeviceInfo, DeviceKind, DeviceSession, ModelRole, SessionOptions,
    },
    error::{Error, Result},
    executor::Session as Cpu,
    onnx::Graph,
    pipeline::{Dictionary, Engine, PipelineConfig},
    tensor::{DType, Tensor},
};
use qppocr_kernels::buf::F32Buf;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

// Idle bytes are free tensor blocks only, not a process memory limit.
// Return detector scratch before yielding between individual text lines.
const IDLE_BYTES: usize = 2 << 20;
const STAGE_BYTES: usize = 4 << 20;
struct ReleaseScratch;
impl Drop for ReleaseScratch {
    fn drop(&mut self) {
        qppocr_kernels::buf::trim_free(IDLE_BYTES);
    }
}
struct PacedCpu {
    classes: usize,
}
struct Stages {
    parts: Vec<Cpu>,
    pool_first: bool,
}

// Keep the stem and the feature-pyramid branches intact. Exposing
// their intermediate outputs across a checkpoint pins large tensors
// that the CPU executor would otherwise recycle inside the same stage.
pub(crate) const DETECTOR_ENDS: [usize; 8] = [5, 7, 32, 48, 95, 133, 137, 140];

impl DeviceContext for PacedCpu {
    fn kind(&self) -> DeviceKind {
        DeviceKind::Cpu
    }
    fn info(&self) -> DeviceInfo {
        CpuContext.info()
    }
    fn create_session(
        &self,
        graph: Graph,
        weights: HashMap<String, Tensor>,
        options: &SessionOptions,
    ) -> Result<Arc<dyn DeviceSession>> {
        if options.model == ModelRole::Rec {
            return Ok(Arc::new(Recognition {
                model: Cpu::from_parts(graph, weights),
                classes: self.classes,
                lines: Mutex::default(),
            }));
        }
        let mut graph = graph;
        let mut pool_first = false;
        let parts = if options.model == ModelRole::Det
            && DETECTOR_ENDS.last() == Some(&graph.nodes.len())
        {
            pool_first = pool_before_conv(&mut graph.nodes);
            detector(graph, weights)
        } else {
            vec![Cpu::from_parts(graph, weights)]
        };
        Ok(Arc::new(Stages { parts, pool_first }))
    }
}

// Hash the actual packed recognition input, including every channel and
// the padding. Its length uniquely determines width for this single-line
// shape. Never reuse a box, a source crop, or an approximate pixel match.
fn line_key(inputs: &[(String, Tensor)]) -> Option<[u8; 32]> {
    let [(_, input)] = inputs else { return None };
    let [1, 3, 48, w] = *input.shape.as_slice() else {
        return None;
    };
    if input.dtype != DType::F32 || w <= 0 || w.checked_mul(144)? != input.f32.len() as i64 {
        return None;
    }
    let mut sha = Sha256::new();
    // 3 * 48 floats per column, always a multiple of a SHA-256 block.
    for block in input.f32.as_chunks::<16>().0 {
        sha.update(block.map(f32::to_le_bytes).as_flattened());
    }
    Some(sha.finalize().into())
}

// The engine accepts a compact (score, index bits) per time step. Match
// its normal CTC reduction, including its first-wins tie rule and the
// dictionary size check that otherwise runs on the full score matrix.
fn ctc_pairs(scores: &Tensor, classes: usize) -> Result<Tensor> {
    let bad = || Error::Graph("识别输出与内置字典不符".into());
    let [batch, steps, count] = *scores.shape.as_slice() else {
        return Err(bad());
    };
    if scores.dtype != DType::F32
        || count <= 0
        || count as usize != classes
        || batch <= 0
        || steps <= 0
        || batch.checked_mul(steps).and_then(|n| n.checked_mul(count))
            != Some(scores.f32.len() as i64)
    {
        return Err(bad());
    }
    let mut pairs = F32Buf::with_zeroed(scores.f32.len() / classes * 2);
    for (row, pair) in scores
        .f32
        .chunks_exact(classes)
        .zip(pairs.chunks_exact_mut(2))
    {
        let (mut best, mut value) = (0, row[0]);
        for (i, &v) in row.iter().enumerate().skip(1) {
            if v > value {
                best = i;
                value = v;
            }
        }
        pair.copy_from_slice(&[value, f32::from_bits(best as u32)]);
    }
    Ok(Tensor {
        shape: vec![batch, steps, 2],
        f32: pairs,
        ..Default::default()
    })
}

// Session-local only. A generation reset or model idle release drops
// every entry. At most 128 * 2 KiB of CTC payload, no retained pixels.
#[derive(Default)]
struct LineCache(VecDeque<([u8; 32], Tensor)>);
impl LineCache {
    fn get(&self, key: &[u8; 32]) -> Option<Tensor> {
        self.0
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }
    fn put(&mut self, key: [u8; 32], pairs: &Tensor) {
        if pairs.f32.len() > 512 {
            return;
        }
        if self.0.len() == 128 {
            self.0.pop_front();
        }
        self.0.push_back((key, pairs.clone()));
    }
}

struct Recognition {
    model: Cpu,
    classes: usize,
    lines: Mutex<LineCache>,
}
#[cfg(test)]
thread_local! {
    pub(crate) static REC_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
impl DeviceSession for Recognition {
    fn kind(&self) -> DeviceKind {
        DeviceKind::Cpu
    }
    fn prefers_host_parallelism(&self) -> bool {
        true
    }
    fn rec_argmax_pairs(&self) -> bool {
        true
    }
    fn run(&self, inputs: Vec<(String, Tensor)>) -> Result<Vec<Tensor>> {
        #[cfg(any(windows, test))]
        if !budget::checkpoint() {
            return Err(Error::Device("已取消识别".into()));
        }
        #[cfg(any(windows, test))]
        let automatic = budget::automatic();
        #[cfg(not(any(windows, test)))]
        let automatic = false;
        let key = if automatic { line_key(&inputs) } else { None };
        if let Some(key) = key {
            if let Some(hit) = self.lines.lock().unwrap().get(&key) {
                #[cfg(test)]
                REC_HITS.set(REC_HITS.get() + 1);
                return Ok(vec![hit]);
            }
        }
        let scores = self.model.run(inputs)?;
        let scores = scores
            .first()
            .ok_or_else(|| Error::Graph("识别输出为空".into()))?;
        let pairs = ctc_pairs(scores, self.classes)?;
        if let Some(key) = key {
            self.lines.lock().unwrap().put(key, &pairs);
        }
        Ok(vec![pairs])
    }
}

#[test]
fn line_key_covers_every_channel_and_cache_is_bounded() {
    let mut inputs = [(
        String::new(),
        Tensor {
            shape: vec![1, 3, 48, 3],
            f32: F32Buf::with_zeroed(432),
            ..Default::default()
        },
    )];
    let key = line_key(&inputs).unwrap();
    for offset in [0, 144, 287, 431] {
        inputs[0].1.f32[offset] = 1.;
        assert_ne!(line_key(&inputs), Some(key));
        inputs[0].1.f32[offset] = 0.;
    }
    inputs[0].1.shape[0] = 2;
    assert!(line_key(&inputs).is_none());
    let mut cache = LineCache::default();
    let mut pairs = Tensor {
        f32: F32Buf::from_vec(&[0.7, f32::from_bits(3)]),
        ..Default::default()
    };
    for n in 0..129 {
        cache.put([n; 32], &pairs);
    }
    assert!(cache.get(&[0; 32]).is_none());
    assert_eq!(cache.get(&[1; 32]).unwrap().f32[1].to_bits(), 3);
    pairs.f32.resize_zeroed(514);
    cache.put([129; 32], &pairs);
    assert!(cache.get(&[129; 32]).is_none());
    assert_eq!(cache.0.len(), 128);
}

#[test]
fn compact_ctc_keeps_ties_blank_repeat_confidence_and_character_steps() {
    use qppocr_core::pipeline::rec::{ctc_decode, ctc_decode_pairs};
    let charset = ["", "中", "A", " "].map(str::to_owned);
    let logits = Tensor {
        shape: vec![1, 5, 4],
        f32: F32Buf::from_vec(&[
            0., 0.5, 0.5, 0., 0., 1., 0., 0., 1., 0., 0., 0., 0., 0.8, 0.2, 0., 0., 0., 0.1, 0.9,
        ]),
        ..Default::default()
    };
    assert!(ctc_pairs(&logits, 5).is_err());
    let output = ctc_pairs(&logits, 4).unwrap();
    assert_eq!(output.shape, [1, 5, 2]);
    let (text, score, marks) = ctc_decode(&logits.f32, 5, 4, &charset);
    let (s, n, positions) = ctc_decode_pairs(&output.f32, 5, &charset);
    assert_eq!(text, "中中 ");
    assert_eq!((text, score.to_bits()), (s, n.to_bits()));
    let offsets = |list: Vec<qppocr_core::pipeline::rec::DecodeMark>| {
        list.into_iter()
            .map(|m| (m.step, m.off))
            .collect::<Vec<_>>()
    };
    assert_eq!(offsets(marks), offsets(positions));
}

// In the Tiny detector stem, MaxPool is the last reader of the large
// first convolution. Run it before the other branch writes its final
// convolution. The join order and both branches' arithmetic stay intact.
// If the model layout changes, keep the model's original execution order.
fn pool_before_conv(nodes: &mut [qppocr_core::onnx::Node]) -> bool {
    let [stem, left, right, pool, join, ..] = nodes else {
        return false;
    };
    if stem.op_type != "Conv"
        || left.op_type != "Conv"
        || right.op_type != "Conv"
        || pool.op_type != "MaxPool"
        || join.op_type != "Concat"
        || [&*stem, &*left, &*right, &*pool]
            .iter()
            .any(|n| n.outputs.len() != 1 || n.outputs[0].is_empty())
        || left.inputs.first() != stem.outputs.first()
        || right.inputs.first() != left.outputs.first()
        || pool.inputs != stem.outputs
        || join.inputs.len() != 2
        || join.inputs[0] != pool.outputs[0]
        || join.inputs[1] != right.outputs[0]
        || right.inputs.contains(&pool.outputs[0])
        || pool.inputs.contains(&right.outputs[0])
    {
        return false;
    }
    nodes.swap(2, 3);
    true
}

#[test]
fn only_reorder_independent_stem_branches() {
    use qppocr_core::onnx::Node;
    fn node(op: &str, inputs: &[&str], out: &str) -> Node {
        Node {
            op_type: op.into(),
            inputs: inputs.iter().map(|s| s.to_string()).collect(),
            outputs: vec![out.into()],
            ..Default::default()
        }
    }
    let base = [
        node("Conv", &["rgb"], "stem"),
        node("Conv", &["stem"], "left"),
        node("Conv", &["left"], "right"),
        node("MaxPool", &["stem"], "pool"),
        node("Concat", &["pool", "right"], "joined"),
    ];
    let mut ok = base.clone();
    assert!(pool_before_conv(&mut ok));
    assert_eq!(ok[2].op_type, "MaxPool");
    assert_eq!(ok[4].inputs, base[4].inputs);
    assert!(!pool_before_conv(&mut ok));
    for n in 0..4 {
        let mut changed = base.clone();
        match n {
            0 => changed[3].inputs[0] = "right".into(),
            1 => changed[2].inputs.push("pool".into()),
            2 => changed[1].outputs.clear(),
            _ => changed[4].inputs.reverse(),
        }
        assert!(!pool_before_conv(&mut changed));
        assert_eq!(changed[2].op_type, "Conv");
    }
}

// The embedded Small detector has 140 topologically ordered, already
// optimized nodes. Group heavy convolutions separately. Across boundaries
// move live tensors, including skip connections, by name. Only tiny shared
// constants are duplicated. No spatial tiling, resize or model changes.
fn detector(mut graph: Graph, mut weights: HashMap<String, Tensor>) -> Vec<Cpu> {
    let mut last = HashMap::new();
    for (i, node) in graph.nodes.iter().enumerate() {
        for name in &node.inputs {
            last.insert(name.clone(), i);
        }
    }
    let mut stages = Vec::with_capacity(DETECTOR_ENDS.len());
    let mut live = graph.inputs;
    let mut start = 0;
    for end in DETECTOR_ENDS {
        let mut stage = Graph {
            inputs: live.clone(),
            nodes: graph.nodes.drain(..end - start).collect(),
            ..Default::default()
        };
        let mut constants = HashMap::new();
        for node in &stage.nodes {
            for name in &node.inputs {
                if let Some(weight) = weights.get(name) {
                    let value = if last[name] >= end {
                        weight.clone()
                    } else {
                        weights.remove(name).unwrap()
                    };
                    constants.insert(name.clone(), value);
                }
            }
            live.extend(node.outputs.iter().cloned());
        }
        live.retain(|name| {
            last.get(name).is_some_and(|&i| i >= end) || graph.outputs.contains(name)
        });
        stage.outputs = if graph.nodes.is_empty() {
            graph.outputs.clone()
        } else {
            live.clone()
        };
        stages.push(Cpu::from_parts(stage, constants));
        start = end;
    }
    stages
}

impl DeviceSession for Stages {
    fn kind(&self) -> DeviceKind {
        DeviceKind::Cpu
    }
    fn prefers_host_parallelism(&self) -> bool {
        true
    }
    fn run(&self, mut inputs: Vec<(String, Tensor)>) -> Result<Vec<Tensor>> {
        for (i, stage) in self.parts.iter().enumerate() {
            #[cfg(any(windows, test))]
            {
                // A paced worker may stay parked for hundreds of milliseconds.
                // Retire only free scratch before yielding. Do not touch the
                // live intermediate outputs, weights or recognition cache.
                if i != 0 && budget::automatic() {
                    qppocr_kernels::buf::trim_free(STAGE_BYTES);
                }
                if !budget::checkpoint() {
                    return Err(Error::Device("已取消识别".into()));
                }
            }
            // Nothing else in the stem needs its released full-sized input.
            // Do not evict free blocks belonging to another scanner.
            let tensors = if self.pool_first && i == 0 {
                qppocr_kernels::buf::with_large_block_limit(STAGE_BYTES, || stage.run(inputs))?
            } else {
                stage.run(inputs)?
            };
            if i + 1 == self.parts.len() {
                if self.parts.len() > 1 {
                    qppocr_kernels::buf::trim_free(IDLE_BYTES);
                }
                return Ok(tensors);
            }
            inputs = stage.graph.outputs.iter().cloned().zip(tensors).collect();
        }
        Err(Error::Graph("空识别模型".into()))
    }
}

pub enum Session {
    Local(Engine),
    #[cfg(test)]
    Reference(qppocr::Engine),
}
impl Session {
    pub fn open() -> Res<Self> {
        let (det, rec, dict) = crate::ocr::models()?;
        // Match qppocr 0.5.0 Tiny/Balanced, with LifeOS's existing overrides.
        let config = PipelineConfig {
            threads: 1,
            cls_thresh: f32::INFINITY,
            rec_height: 48,
            det_max_side: 960,
            det_limit_side_len: 128,
            rec_shards: 1,
            retry_conf: 0.,
            ..Default::default()
        };
        Engine::open_bytes_with(
            &PacedCpu {
                classes: dict.lines().count() + 2, // blank + dictionary + space
            },
            &det,
            &rec,
            None,
            "tiny",
            Dictionary::Text(dict),
            config,
        )
        .map(Self::Local)
        .map_err(|e| format!("本地文字模型加载失败 · {e}"))
    }
    pub fn read(&self, image: &qppocr::Image) -> Res<Vec<qppocr::TextLine>> {
        let _scratch = ReleaseScratch;
        let result = match self {
            Self::Local(engine) => engine.run(image).map_err(|e| e.to_string()),
            #[cfg(test)]
            Self::Reference(engine) => engine.run(image).map_err(|e| e.to_string()),
        }
        .map_err(|e| format!("本地识别失败 · {e}"))?;
        let mut lines = result.lines;
        lines.retain(|l| !l.text.trim().is_empty() && l.confidence.is_finite());
        Ok(lines)
    }
}

#[test]
fn trimming_free_blocks_never_steals_live_weights() {
    use qppocr_kernels::buf::{trim_free, F32Buf};
    let live = F32Buf::from_vec(&[2., 3., 5., 7.]);
    let mut scratch = Vec::new();
    for _ in 0..4 {
        scratch.push(F32Buf::with_zeroed(1 << 20));
    }
    drop(scratch);
    let (before, after) = trim_free(IDLE_BYTES);
    assert!(after <= IDLE_BYTES && before <= 12 << 20);
    assert_eq!(trim_free(0).1, 0);
    assert_eq!(live.as_slice(), &[2., 3., 5., 7.]);
    eprintln!(
        "OCR free pool (concurrent test): {} -> {} KiB",
        before >> 10,
        after >> 10
    )
}
