//! The part of the system's OpenGL that is used here.

use std::ffi::{c_char, c_void};

#[cfg_attr(target_os = "macos", link(name = "OpenGL", kind = "framework"))]
#[cfg_attr(target_os = "linux", link(name = "GL"))]
extern "C" {
    pub fn glActiveTexture(a0: u32);
    pub fn glAttachShader(a0: u32, a1: u32);
    pub fn glBeginQuery(a0: u32, a1: u32);
    pub fn glBeginTransformFeedback(a0: u32);
    pub fn glBindAttribLocation(a0: u32, a1: u32, a2: *const c_char);
    pub fn glBindBuffer(a0: u32, a1: u32);
    pub fn glBindBufferBase(a0: u32, a1: u32, a2: u32);
    pub fn glBindBufferRange(a0: u32, a1: u32, a2: u32, a3: isize, a4: isize);
    pub fn glBindFramebuffer(a0: u32, a1: u32);
    pub fn glBindRenderbuffer(a0: u32, a1: u32);
    pub fn glBindSampler(a0: u32, a1: u32);
    pub fn glBindTexture(a0: u32, a1: u32);
    pub fn glBindTransformFeedback(a0: u32, a1: u32);
    pub fn glBindVertexArray(a0: u32);
    pub fn glBlendColor(a0: f32, a1: f32, a2: f32, a3: f32);
    pub fn glBlendEquation(a0: u32);
    pub fn glBlendEquationSeparate(a0: u32, a1: u32);
    pub fn glBlendFunc(a0: u32, a1: u32);
    pub fn glBlendFuncSeparate(a0: u32, a1: u32, a2: u32, a3: u32);
    pub fn glBlitFramebuffer(
        a0: i32,
        a1: i32,
        a2: i32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: i32,
        a7: i32,
        a8: u32,
        a9: u32,
    );
    pub fn glBufferData(a0: u32, a1: isize, a2: *const c_void, a3: u32);
    pub fn glBufferSubData(a0: u32, a1: isize, a2: isize, a3: *const c_void);
    pub fn glCheckFramebufferStatus(a0: u32) -> u32;
    pub fn glClear(a0: u32);
    pub fn glClearBufferfi(a0: u32, a1: i32, a2: f32, a3: i32);
    pub fn glClearBufferfv(a0: u32, a1: i32, a2: *const f32);
    pub fn glClearBufferiv(a0: u32, a1: i32, a2: *const i32);
    pub fn glClearBufferuiv(a0: u32, a1: i32, a2: *const u32);
    pub fn glClearColor(a0: f32, a1: f32, a2: f32, a3: f32);
    pub fn glClearDepth(a0: f64);
    pub fn glClearStencil(a0: i32);
    pub fn glColorMask(a0: u8, a1: u8, a2: u8, a3: u8);
    pub fn glCompileShader(a0: u32);
    pub fn glCompressedTexImage2D(
        a0: u32,
        a1: i32,
        a2: u32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: i32,
        a7: *const c_void,
    );
    pub fn glCompressedTexSubImage2D(
        a0: u32,
        a1: i32,
        a2: i32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: u32,
        a7: i32,
        a8: *const c_void,
    );
    pub fn glCopyBufferSubData(a0: u32, a1: u32, a2: isize, a3: isize, a4: isize);
    pub fn glCopyTexImage2D(a0: u32, a1: i32, a2: u32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32);
    pub fn glCopyTexSubImage2D(
        a0: u32,
        a1: i32,
        a2: i32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: i32,
        a7: i32,
    );
    pub fn glCopyTexSubImage3D(
        a0: u32,
        a1: i32,
        a2: i32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: i32,
        a7: i32,
        a8: i32,
    );
    pub fn glCreateProgram() -> u32;
    pub fn glCreateShader(a0: u32) -> u32;
    pub fn glCullFace(a0: u32);
    pub fn glDeleteBuffers(a0: i32, a1: *const u32);
    pub fn glDeleteFramebuffers(a0: i32, a1: *const u32);
    pub fn glDeleteProgram(a0: u32);
    pub fn glDeleteQueries(a0: i32, a1: *const u32);
    pub fn glDeleteRenderbuffers(a0: i32, a1: *const u32);
    pub fn glDeleteSamplers(a0: i32, a1: *const u32);
    pub fn glDeleteShader(a0: u32);
    pub fn glDeleteTextures(a0: i32, a1: *const u32);
    pub fn glDeleteTransformFeedbacks(a0: i32, a1: *const u32);
    pub fn glDeleteVertexArrays(a0: i32, a1: *const u32);
    pub fn glDepthFunc(a0: u32);
    pub fn glDepthMask(a0: u8);
    pub fn glDepthRange(a0: f64, a1: f64);
    pub fn glDetachShader(a0: u32, a1: u32);
    pub fn glDisable(a0: u32);
    pub fn glDisableVertexAttribArray(a0: u32);
    pub fn glDrawArrays(a0: u32, a1: i32, a2: i32);
    pub fn glDrawArraysInstanced(a0: u32, a1: i32, a2: i32, a3: i32);
    pub fn glDrawBuffers(a0: i32, a1: *const u32);
    pub fn glDrawElements(a0: u32, a1: i32, a2: u32, a3: *const c_void);
    pub fn glDrawElementsInstanced(a0: u32, a1: i32, a2: u32, a3: *const c_void, a4: i32);
    pub fn glEnable(a0: u32);
    pub fn glEnableVertexAttribArray(a0: u32);
    pub fn glEndQuery(a0: u32);
    pub fn glEndTransformFeedback();
    pub fn glFinish();
    pub fn glFlush();
    pub fn glFramebufferRenderbuffer(a0: u32, a1: u32, a2: u32, a3: u32);
    pub fn glFramebufferTexture2D(a0: u32, a1: u32, a2: u32, a3: u32, a4: i32);
    pub fn glFramebufferTextureLayer(a0: u32, a1: u32, a2: u32, a3: i32, a4: i32);
    pub fn glFrontFace(a0: u32);
    pub fn glGenBuffers(a0: i32, a1: *mut u32);
    pub fn glGenFramebuffers(a0: i32, a1: *mut u32);
    pub fn glGenQueries(a0: i32, a1: *mut u32);
    pub fn glGenRenderbuffers(a0: i32, a1: *mut u32);
    pub fn glGenSamplers(a0: i32, a1: *mut u32);
    pub fn glGenTextures(a0: i32, a1: *mut u32);
    pub fn glGenTransformFeedbacks(a0: i32, a1: *mut u32);
    pub fn glGenVertexArrays(a0: i32, a1: *mut u32);
    pub fn glGenerateMipmap(a0: u32);
    pub fn glGetActiveAttrib(
        a0: u32,
        a1: u32,
        a2: i32,
        a3: *mut i32,
        a4: *mut i32,
        a5: *mut u32,
        a6: *mut c_char,
    );
    pub fn glGetActiveUniform(
        a0: u32,
        a1: u32,
        a2: i32,
        a3: *mut i32,
        a4: *mut i32,
        a5: *mut u32,
        a6: *mut c_char,
    );
    pub fn glGetActiveUniformBlockiv(a0: u32, a1: u32, a2: u32, a3: *mut i32);
    pub fn glGetActiveUniformBlockName(a0: u32, a1: u32, a2: i32, a3: *mut i32, a4: *mut c_char);
    pub fn glGetActiveUniformsiv(a0: u32, a1: i32, a2: *const u32, a3: u32, a4: *mut i32);
    pub fn glGetAttribLocation(a0: u32, a1: *const c_char) -> i32;
    pub fn glGetBufferParameteriv(a0: u32, a1: u32, a2: *mut i32);
    pub fn glGetBufferSubData(a0: u32, a1: isize, a2: isize, a3: *mut c_void);
    pub fn glGetError() -> u32;
    pub fn glGetFloatv(a0: u32, a1: *mut f32);
    pub fn glGetFramebufferAttachmentParameteriv(a0: u32, a1: u32, a2: u32, a3: *mut i32);
    pub fn glGetIntegerv(a0: u32, a1: *mut i32);
    pub fn glGetIntegeri_v(a0: u32, a1: u32, a2: *mut i32);
    pub fn glGetInternalformativ(a0: u32, a1: u32, a2: u32, a3: i32, a4: *mut i32);
    pub fn glGetProgramInfoLog(a0: u32, a1: i32, a2: *mut i32, a3: *mut c_char);
    pub fn glGetProgramiv(a0: u32, a1: u32, a2: *mut i32);
    pub fn glGetQueryObjectuiv(a0: u32, a1: u32, a2: *mut u32);
    pub fn glGetRenderbufferParameteriv(a0: u32, a1: u32, a2: *mut i32);
    pub fn glGetSamplerParameterfv(a0: u32, a1: u32, a2: *mut f32);
    pub fn glGetShaderInfoLog(a0: u32, a1: i32, a2: *mut i32, a3: *mut c_char);
    pub fn glGetShaderiv(a0: u32, a1: u32, a2: *mut i32);
    pub fn glGetTexParameterfv(a0: u32, a1: u32, a2: *mut f32);
    pub fn glGetTransformFeedbackVarying(
        a0: u32,
        a1: u32,
        a2: i32,
        a3: *mut i32,
        a4: *mut i32,
        a5: *mut u32,
        a6: *mut c_char,
    );
    pub fn glGetUniformLocation(a0: u32, a1: *const c_char) -> i32;
    pub fn glGetUniformfv(a0: u32, a1: i32, a2: *mut f32);
    pub fn glGetUniformiv(a0: u32, a1: i32, a2: *mut i32);
    pub fn glGetUniformuiv(a0: u32, a1: i32, a2: *mut u32);
    pub fn glGetVertexAttribfv(a0: u32, a1: u32, a2: *mut f32);
    pub fn glGetVertexAttribiv(a0: u32, a1: u32, a2: *mut i32);
    pub fn glHint(a0: u32, a1: u32);
    pub fn glIsEnabled(a0: u32) -> u8;
    pub fn glLineWidth(a0: f32);
    pub fn glLinkProgram(a0: u32);
    pub fn glPauseTransformFeedback();
    pub fn glPixelStorei(a0: u32, a1: i32);
    pub fn glPolygonOffset(a0: f32, a1: f32);
    pub fn glPrimitiveRestartIndex(a0: u32);
    pub fn glReadBuffer(a0: u32);
    pub fn glReadPixels(a0: i32, a1: i32, a2: i32, a3: i32, a4: u32, a5: u32, a6: *mut c_void);
    pub fn glRenderbufferStorage(a0: u32, a1: u32, a2: i32, a3: i32);
    pub fn glRenderbufferStorageMultisample(a0: u32, a1: i32, a2: u32, a3: i32, a4: i32);
    pub fn glResumeTransformFeedback();
    pub fn glSampleCoverage(a0: f32, a1: u8);
    pub fn glSamplerParameterf(a0: u32, a1: u32, a2: f32);
    pub fn glSamplerParameteri(a0: u32, a1: u32, a2: i32);
    pub fn glScissor(a0: i32, a1: i32, a2: i32, a3: i32);
    pub fn glShaderSource(a0: u32, a1: i32, a2: *const *const c_char, a3: *const i32);
    pub fn glStencilFunc(a0: u32, a1: i32, a2: u32);
    pub fn glStencilFuncSeparate(a0: u32, a1: u32, a2: i32, a3: u32);
    pub fn glStencilMask(a0: u32);
    pub fn glStencilMaskSeparate(a0: u32, a1: u32);
    pub fn glStencilOp(a0: u32, a1: u32, a2: u32);
    pub fn glStencilOpSeparate(a0: u32, a1: u32, a2: u32, a3: u32);
    pub fn glTexImage2D(
        a0: u32,
        a1: i32,
        a2: i32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: u32,
        a7: u32,
        a8: *const c_void,
    );
    pub fn glTexImage3D(
        a0: u32,
        a1: i32,
        a2: i32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: i32,
        a7: u32,
        a8: u32,
        a9: *const c_void,
    );
    pub fn glTexParameterf(a0: u32, a1: u32, a2: f32);
    pub fn glTexParameteri(a0: u32, a1: u32, a2: i32);
    pub fn glTexStorage2D(a0: u32, a1: i32, a2: u32, a3: i32, a4: i32);
    pub fn glTexStorage3D(a0: u32, a1: i32, a2: u32, a3: i32, a4: i32, a5: i32);
    pub fn glTexSubImage2D(
        a0: u32,
        a1: i32,
        a2: i32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: u32,
        a7: u32,
        a8: *const c_void,
    );
    pub fn glTexSubImage3D(
        a0: u32,
        a1: i32,
        a2: i32,
        a3: i32,
        a4: i32,
        a5: i32,
        a6: i32,
        a7: i32,
        a8: u32,
        a9: u32,
        a10: *const c_void,
    );
    pub fn glTransformFeedbackVaryings(a0: u32, a1: i32, a2: *const *const c_char, a3: u32);
    pub fn glUniform1f(a0: i32, a1: f32);
    pub fn glUniform1fv(a0: i32, a1: i32, a2: *const f32);
    pub fn glUniform1i(a0: i32, a1: i32);
    pub fn glUniform1iv(a0: i32, a1: i32, a2: *const i32);
    pub fn glUniform1ui(a0: i32, a1: u32);
    pub fn glUniform1uiv(a0: i32, a1: i32, a2: *const u32);
    pub fn glUniform2f(a0: i32, a1: f32, a2: f32);
    pub fn glUniform2fv(a0: i32, a1: i32, a2: *const f32);
    pub fn glUniform2i(a0: i32, a1: i32, a2: i32);
    pub fn glUniform2iv(a0: i32, a1: i32, a2: *const i32);
    pub fn glUniform2ui(a0: i32, a1: u32, a2: u32);
    pub fn glUniform2uiv(a0: i32, a1: i32, a2: *const u32);
    pub fn glUniform3f(a0: i32, a1: f32, a2: f32, a3: f32);
    pub fn glUniform3fv(a0: i32, a1: i32, a2: *const f32);
    pub fn glUniform3i(a0: i32, a1: i32, a2: i32, a3: i32);
    pub fn glUniform3iv(a0: i32, a1: i32, a2: *const i32);
    pub fn glUniform3ui(a0: i32, a1: u32, a2: u32, a3: u32);
    pub fn glUniform3uiv(a0: i32, a1: i32, a2: *const u32);
    pub fn glUniform4f(a0: i32, a1: f32, a2: f32, a3: f32, a4: f32);
    pub fn glUniform4fv(a0: i32, a1: i32, a2: *const f32);
    pub fn glUniform4i(a0: i32, a1: i32, a2: i32, a3: i32, a4: i32);
    pub fn glUniform4iv(a0: i32, a1: i32, a2: *const i32);
    pub fn glUniform4ui(a0: i32, a1: u32, a2: u32, a3: u32, a4: u32);
    pub fn glUniform4uiv(a0: i32, a1: i32, a2: *const u32);
    pub fn glUniformBlockBinding(a0: u32, a1: u32, a2: u32);
    pub fn glUniformMatrix2fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUniformMatrix2x3fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUniformMatrix2x4fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUniformMatrix3fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUniformMatrix3x2fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUniformMatrix3x4fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUniformMatrix4fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUniformMatrix4x2fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUniformMatrix4x3fv(a0: i32, a1: i32, a2: u8, a3: *const f32);
    pub fn glUseProgram(a0: u32);
    pub fn glValidateProgram(a0: u32);
    pub fn glVertexAttrib1f(a0: u32, a1: f32);
    pub fn glVertexAttrib2f(a0: u32, a1: f32, a2: f32);
    pub fn glVertexAttrib3f(a0: u32, a1: f32, a2: f32, a3: f32);
    pub fn glVertexAttrib4f(a0: u32, a1: f32, a2: f32, a3: f32, a4: f32);
    pub fn glVertexAttribDivisor(a0: u32, a1: u32);
    pub fn glVertexAttribI4i(a0: u32, a1: i32, a2: i32, a3: i32, a4: i32);
    pub fn glVertexAttribI4ui(a0: u32, a1: u32, a2: u32, a3: u32, a4: u32);
    pub fn glVertexAttribIPointer(a0: u32, a1: i32, a2: u32, a3: i32, a4: *const c_void);
    pub fn glVertexAttribPointer(a0: u32, a1: i32, a2: u32, a3: u8, a4: i32, a5: *const c_void);
    pub fn glViewport(a0: i32, a1: i32, a2: i32, a3: i32);
}
