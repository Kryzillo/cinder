//! The scene on OpenGL (Linux), drawn with the context eframe's window already has: two off-screen pictures the
//! size the level asks for, each pass reading the one and writing the other.

use super::Scene;
use eframe::glow::{self, HasContext as _};
use std::sync::Arc;

/// One triangle that covers the picture, from the vertex's number alone: no buffers to set up.
const VERTEX: &str = "
void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}";

/// The work: for every pixel, `u_steps` rounds of folding and turning a point (an orbit fractal, which a driver
/// can't shortcut), coloured by where it went and blended with the last pass's picture, so that each pass depends
/// on the one before and the card's memory is read as well as written. The first rounds draw the picture and the
/// later ones count for less and less: the point ends up everywhere, so counted alike they average to one flat
/// colour, with nothing to see an artefact against. Kept in step with the Direct3D version.
const FRAGMENT: &str = "
precision highp float;
uniform vec2 u_res;
uniform float u_time;
uniform int u_steps;
uniform sampler2D u_prev;
out vec4 o_color;
void main() {
    vec2 p = (gl_FragCoord.xy * 2.0 - u_res) / u_res.y * 1.5;
    float t = u_time * 0.2;
    vec3 col = vec3(0.0);
    float weight = 0.3;
    for (int i = 0; i < u_steps; i++) {
        float fi = float(i);
        p = abs(p) / max(dot(p, p), 0.02) - vec2(0.9 + 0.1 * sin(t), 0.6 + 0.1 * cos(t * 1.3));
        float a = t + fi * 0.37;
        float c = cos(a);
        float s = sin(a);
        p = vec2(c * p.x - s * p.y, s * p.x + c * p.y);
        col += (0.5 + 0.5 * cos(vec3(0.0, 2.1, 4.2) + length(p) * 2.0 + fi * 0.25)) * exp(-0.3 * dot(p, p)) * weight;
        weight *= 0.75;
    }
    vec3 old = texture(u_prev, gl_FragCoord.xy / u_res + 0.002 * vec2(cos(t * 5.0), sin(t * 5.0))).rgb;
    o_color = vec4(mix(col, old, 0.5), 1.0);
}";

pub struct Renderer {
    gl: Arc<glow::Context>,
    scene: Scene,
    program: glow::Program,
    vao: glow::VertexArray,
    /// The two pictures and the framebuffers that draw into them; `at` is the one drawn last.
    pictures: [glow::Texture; 2],
    targets: [glow::Framebuffer; 2],
    at: usize,
    /// u_res, u_time, u_steps
    uniforms: [Option<glow::UniformLocation>; 3],
}

impl Renderer {
    /// Builds the scene, and names the renderer that will draw it ("AMD Radeon RX 7900 XTX (radeonsi, …)").
    pub fn new(cc: &eframe::CreationContext<'_>, scene: Scene) -> Result<(Self, String), String> {
        let gl = cc.gl.clone().ok_or("The test window has no OpenGL to draw with.")?;
        let version = eframe::egui_glow::ShaderVersion::get(&gl);
        if !version.is_new_shader_interface() {
            return Err("The graphics driver's OpenGL is too old for the test: it needs OpenGL 3.1 or OpenGL ES 3.0.".into());
        }
        let cant = |what: &str, why: String| format!("The graphics driver couldn't set up the test's {what}: {}.", why.trim().trim_end_matches('.'));
        // SAFETY: the window's context is current on this thread (eframe made it so before calling here), every
        // object used was just made by it, and everything bound is unbound again before returning
        unsafe {
            let name = gl.get_parameter_string(glow::RENDERER);
            let program = gl.create_program().map_err(|e| cant("scene", e))?;
            for (kind, body) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let shader = gl.create_shader(kind).map_err(|e| cant("scene", e))?;
                gl.shader_source(shader, &format!("{}{body}", version.version_declaration()));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(cant("scene", gl.get_shader_info_log(shader)));
                }
                gl.attach_shader(program, shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(cant("scene", gl.get_program_info_log(program)));
            }
            let uniforms = ["u_res", "u_time", "u_steps"].map(|u| gl.get_uniform_location(program, u));
            let vao = gl.create_vertex_array().map_err(|e| cant("scene", e))?;
            let (mut pictures, mut targets) = (Vec::new(), Vec::new());
            for _ in 0..2 {
                let (picture, target) = (gl.create_texture().map_err(|e| cant("picture", e))?, gl.create_framebuffer().map_err(|e| cant("picture", e))?);
                gl.bind_texture(glow::TEXTURE_2D, Some(picture));
                gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, scene.w as i32, scene.h as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(None));
                for (param, value) in [(glow::TEXTURE_MIN_FILTER, glow::LINEAR), (glow::TEXTURE_MAG_FILTER, glow::LINEAR), (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE), (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, param, value as i32);
                }
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(picture), 0);
                let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
                // start from black, not from whatever the memory held
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                gl.bind_texture(glow::TEXTURE_2D, None);
                if status != glow::FRAMEBUFFER_COMPLETE {
                    return Err(cant("picture", format!("a {}×{} picture is more than it can draw into (status 0x{status:X})", scene.w, scene.h)));
                }
                pictures.push(picture);
                targets.push(target);
            }
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                return Err(cant("picture", format!("OpenGL error 0x{error:X}, with a {}×{} picture", scene.w, scene.h)));
            }
            Ok((Renderer { gl, scene, program, vao, pictures: [pictures[0], pictures[1]], targets: [targets[0], targets[1]], at: 0, uniforms }, name))
        }
    }

    /// Hands the card `passes` redraws of the scene without waiting for them: as one piece, or with `strips` above
    /// one, each pass as that many pieces.
    pub fn queue(&mut self, passes: u32, strips: u32, time: f32) {
        let (gl, Scene { w, h, steps, .. }) = (&self.gl, self.scene);
        // SAFETY: as in `new`; egui's painter sets every piece of state it needs again before it draws, bar the
        // framebuffer, which is put back here
        unsafe {
            gl.disable(glow::BLEND);
            gl.enable(glow::SCISSOR_TEST);
            gl.viewport(0, 0, w as i32, h as i32);
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.active_texture(glow::TEXTURE0);
            gl.uniform_2_f32(self.uniforms[0].as_ref(), w as f32, h as f32);
            gl.uniform_1_f32(self.uniforms[1].as_ref(), time);
            gl.uniform_1_i32(self.uniforms[2].as_ref(), steps as i32);
            for _ in 0..passes {
                let to = 1 - self.at;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.targets[to]));
                gl.bind_texture(glow::TEXTURE_2D, Some(self.pictures[self.at]));
                for s in 0..strips {
                    let (y0, y1) = (h * s / strips, h * (s + 1) / strips);
                    gl.scissor(0, y0 as i32, w as i32, (y1 - y0) as i32);
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                    // a pass that's cut up goes to the card strip by strip, so other programs' drawing fits between
                    if strips > 1 {
                        gl.flush();
                    }
                }
                self.at = to;
            }
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.flush();
        }
    }

    /// Waits until everything queued has been drawn. Err when the driver took the context away and says so, as OpenGL
    /// puts it. eframe's contexts don't ask to be told, so Mesa's AMD driver ends this program after a reset instead
    /// (signal 6, which `super::super::ended` explains); the check is for drivers that report it anyway.
    pub fn wait(&mut self) -> Result<(), String> {
        // SAFETY: as in `new`
        let error = unsafe {
            self.gl.finish();
            self.gl.get_error()
        };
        // shortcut: other OpenGL errors (out of memory) aren't looked at; report them if a tester's run needs it
        if error == glow::CONTEXT_LOST { Err("OpenGL reported that its context was lost".into()) } else { Ok(()) }
    }

    /// The picture, for the window to show. egui owns the texture's lifetime from here, which is the program's.
    pub fn picture(&self, frame: &mut eframe::Frame) -> egui::TextureId {
        frame.register_native_glow_texture(self.pictures[0])
    }
}
