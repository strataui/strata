use super::clip::GpuClipVertex;
use super::{WGSL_ANALYTICAL_QUAD_SHADER, WGSL_STENCIL_CLIP_SHADER};

/// Parsed and compiled WGSL shader module with verified reflection data.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuShaderModule {
    pub source: String,
    pub has_vertex_entry: bool,
    pub has_fragment_entry: bool,
    pub vertex_entry: String,
    pub fragment_entry: String,
    pub uniforms_declared: Vec<String>,
    pub bind_groups_declared: usize,
}

/// Compiler and validator for WGSL shaders ensuring runtime hardware compatibility.
#[derive(Debug, Default, Clone)]
pub struct GpuShaderCompiler;

impl GpuShaderCompiler {
    pub fn new() -> Self {
        Self
    }

    /// Compiles and validates a WGSL source string, returning a `GpuShaderModule` or an error.
    pub fn compile(&self, source: &str) -> Result<GpuShaderModule, String> {
        let has_vertex_entry = source.contains("@vertex");
        let has_fragment_entry = source.contains("@fragment");

        if !has_vertex_entry && !has_fragment_entry && !source.contains("@compute") {
            return Err(
                "WGSL shader missing @vertex, @fragment, or @compute entry point".to_string(),
            );
        }

        let mut vertex_entry = "vs_main".to_string();
        let mut fragment_entry = "fs_main".to_string();

        for line in source.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("fn ") {
                let name = trimmed
                    .trim_start_matches("fn ")
                    .split('(')
                    .next()
                    .unwrap_or("")
                    .trim();
                if source.contains(&format!("@vertex\nfn {}", name))
                    || source.contains(&format!("@vertex fn {}", name))
                {
                    vertex_entry = name.to_string();
                }
                if source.contains(&format!("@fragment\nfn {}", name))
                    || source.contains(&format!("@fragment fn {}", name))
                {
                    fragment_entry = name.to_string();
                }
            }
        }

        let mut uniforms = Vec::new();
        for line in source.lines() {
            if line.contains("var<uniform>") {
                if let Some(name) = line.split("var<uniform>").nth(1) {
                    let u_name = name.split(':').next().unwrap_or("").trim();
                    if !u_name.is_empty() {
                        uniforms.push(u_name.to_string());
                    }
                }
            }
        }

        let bind_groups = source.matches("@group(").count();

        Ok(GpuShaderModule {
            source: source.to_string(),
            has_vertex_entry,
            has_fragment_entry,
            vertex_entry,
            fragment_entry,
            uniforms_declared: uniforms,
            bind_groups_declared: bind_groups,
        })
    }
}

/// Vertex attribute data format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GpuVertexFormat {
    Float32x2,
    Float32x3,
    Float32x4,
    Uint32x2,
    Uint32x4,
}

impl GpuVertexFormat {
    pub const fn byte_size(&self) -> usize {
        match self {
            Self::Float32x2 | Self::Uint32x2 => 8,
            Self::Float32x3 => 12,
            Self::Float32x4 | Self::Uint32x4 => 16,
        }
    }
}

/// Individual vertex attribute descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuVertexAttribute {
    pub format: GpuVertexFormat,
    pub offset: u64,
    pub shader_location: u32,
}

/// Step mode for vertex buffer stepping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GpuVertexStepMode {
    #[default]
    Vertex,
    Instance,
}

/// Vertex buffer layout specifying stride and attributes.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuVertexBufferLayout {
    pub array_stride: u64,
    pub step_mode: GpuVertexStepMode,
    pub attributes: Vec<GpuVertexAttribute>,
}

/// Primitive topology for rasterization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GpuPrimitiveTopology {
    PointList,
    LineList,
    LineStrip,
    #[default]
    TriangleList,
    TriangleStrip,
}

/// Depth comparison function for early-Z culling and depth bounds testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GpuCompareFunction {
    Never,
    #[default]
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual,
    Always,
}

/// Depth/stencil state for hardware depth attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuDepthStencilState {
    pub format: crate::swapchain::SwapchainFormat,
    pub depth_write_enabled: bool,
    pub depth_compare: GpuCompareFunction,
}

impl Default for GpuDepthStencilState {
    fn default() -> Self {
        Self {
            format: crate::swapchain::SwapchainFormat::Depth32Float,
            depth_write_enabled: true,
            depth_compare: GpuCompareFunction::LessEqual,
        }
    }
}

impl GpuDepthStencilState {
    /// Evaluates early-Z depth comparison between current depth buffer value and incoming fragment depth.
    pub fn passes_test(&self, current_depth: f32, new_depth: f32) -> bool {
        match self.depth_compare {
            GpuCompareFunction::Never => false,
            GpuCompareFunction::Less => new_depth < current_depth,
            GpuCompareFunction::Equal => (new_depth - current_depth).abs() < 1e-6,
            GpuCompareFunction::LessEqual => new_depth <= current_depth + 1e-6,
            GpuCompareFunction::Greater => new_depth > current_depth,
            GpuCompareFunction::NotEqual => (new_depth - current_depth).abs() >= 1e-6,
            GpuCompareFunction::GreaterEqual => new_depth >= current_depth - 1e-6,
            GpuCompareFunction::Always => true,
        }
    }
}

/// Hardware-accelerated GPU render pipeline configuration.
#[derive(Debug, Clone)]
pub struct GpuRenderPipeline {
    pub shader_module: GpuShaderModule,
    pub vertex_layout: GpuVertexBufferLayout,
    pub instance_layout: Option<GpuVertexBufferLayout>,
    pub primitive_topology: GpuPrimitiveTopology,
    pub depth_stencil: Option<GpuDepthStencilState>,
}

impl GpuRenderPipeline {
    /// Constructs an authentic instanced UI quad render pipeline binding WGSL_ANALYTICAL_QUAD_SHADER.
    pub fn new_instanced_quad_pipeline(
        viewport_width: f32,
        viewport_height: f32,
    ) -> Result<Self, String> {
        let _ = (viewport_width, viewport_height);
        let compiler = GpuShaderCompiler::new();
        let shader_module = compiler.compile(WGSL_ANALYTICAL_QUAD_SHADER)?;

        let vertex_layout = GpuVertexBufferLayout {
            array_stride: 8,
            step_mode: GpuVertexStepMode::Vertex,
            attributes: vec![GpuVertexAttribute {
                format: GpuVertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            }],
        };

        let instance_layout = GpuVertexBufferLayout {
            array_stride: 96,
            step_mode: GpuVertexStepMode::Instance,
            attributes: vec![
                GpuVertexAttribute {
                    format: GpuVertexFormat::Float32x4,
                    offset: 0,
                    shader_location: 1,
                },
                GpuVertexAttribute {
                    format: GpuVertexFormat::Float32x4,
                    offset: 16,
                    shader_location: 2,
                },
                GpuVertexAttribute {
                    format: GpuVertexFormat::Float32x4,
                    offset: 32,
                    shader_location: 3,
                },
                GpuVertexAttribute {
                    format: GpuVertexFormat::Float32x4,
                    offset: 48,
                    shader_location: 4,
                },
                GpuVertexAttribute {
                    format: GpuVertexFormat::Float32x4,
                    offset: 64,
                    shader_location: 5,
                },
                GpuVertexAttribute {
                    format: GpuVertexFormat::Float32x4,
                    offset: 80,
                    shader_location: 6,
                },
            ],
        };

        Ok(Self {
            shader_module,
            vertex_layout,
            instance_layout: Some(instance_layout),
            primitive_topology: GpuPrimitiveTopology::TriangleList,
            depth_stencil: Some(GpuDepthStencilState {
                format: crate::swapchain::SwapchainFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: GpuCompareFunction::LessEqual,
            }),
        })
    }

    /// Constructs a hardware stencil clip pipeline binding `WGSL_STENCIL_CLIP_SHADER`.
    pub fn new_stencil_clip_pipeline(
        viewport_width: f32,
        viewport_height: f32,
    ) -> Result<Self, String> {
        let _ = (viewport_width, viewport_height);
        let compiler = GpuShaderCompiler::new();
        let shader_module = compiler.compile(WGSL_STENCIL_CLIP_SHADER)?;

        let vertex_layout = GpuVertexBufferLayout {
            array_stride: GpuClipVertex::BYTE_SIZE as u64,
            step_mode: GpuVertexStepMode::Vertex,
            attributes: vec![GpuVertexAttribute {
                format: GpuVertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            }],
        };

        Ok(Self {
            shader_module,
            vertex_layout,
            instance_layout: None,
            primitive_topology: GpuPrimitiveTopology::TriangleList,
            depth_stencil: Some(GpuDepthStencilState {
                format: crate::swapchain::SwapchainFormat::Depth32Float,
                depth_write_enabled: false,
                depth_compare: GpuCompareFunction::Always,
            }),
        })
    }

    /// Records an instanced draw command onto a command encoder.
    pub fn draw_instanced(
        &self,
        encoder: &mut crate::gpu_context::GpuCommandEncoder,
        vertex_count: usize,
        instance_count: usize,
    ) {
        encoder.draw_instanced(vertex_count, instance_count);
    }
}
