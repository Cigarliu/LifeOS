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
    tensor::Tensor,
};
use std::{collections::HashMap, sync::Arc};

// Idle bytes are free tensor blocks only, not a process memory limit.
// Return detector scratch before yielding between individual text lines.
const IDLE_BYTES: usize = 8 << 20;
struct ReleaseScratch;
impl Drop for ReleaseScratch {
    fn drop(&mut self) {
        qppocr_kernels::buf::trim_free(IDLE_BYTES);
    }
}
struct PacedCpu;
struct Stages(Vec<Cpu>);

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
        let stages = if options.model == ModelRole::Det
            && DETECTOR_ENDS.last() == Some(&graph.nodes.len())
        {
            detector(graph, weights)
        } else {
            vec![Cpu::from_parts(graph, weights)]
        };
        Ok(Arc::new(Stages(stages)))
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
        for (i, stage) in self.0.iter().enumerate() {
            #[cfg(any(windows, test))]
            if !budget::checkpoint() {
                return Err(Error::Device("已取消识别".into()));
            }
            let tensors = stage.run(inputs)?;
            if i + 1 == self.0.len() {
                if self.0.len() > 1 {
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
            &PacedCpu,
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
    assert!(after <= IDLE_BYTES && before <= 48 << 20);
    assert_eq!(trim_free(0).1, 0);
    assert_eq!(live.as_slice(), &[2., 3., 5., 7.]);
    eprintln!(
        "OCR free pool (concurrent test): {} -> {} KiB",
        before >> 10,
        after >> 10
    )
}
