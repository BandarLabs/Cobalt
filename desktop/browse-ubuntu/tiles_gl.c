// GTK owns the desktop GL context. Only use it during realize, render and unrealize.
// The engine's WebGL contexts live in another process.
#define GL_GLEXT_PROTOTYPES
#include <GL/glcorearb.h>
#include <stdio.h>
#include <stdlib.h>

struct Renderer {
    GLuint program, vao;
    GLint rectangle, color, textured;
};

static GLuint shader(GLenum kind, const char *source) {
    GLuint id = glCreateShader(kind);
    glShaderSource(id, 1, &source, NULL);
    glCompileShader(id);
    GLint ok;
    glGetShaderiv(id, GL_COMPILE_STATUS, &ok);
    if (ok) return id;
    char info[512];
    glGetShaderInfoLog(id, sizeof info, NULL, info);
    fprintf(stderr, "Smalt shader: %s\n", info);
    glDeleteShader(id);
    return 0;
}

struct Renderer *smalt_create(void) {
    GLuint vert = shader(GL_VERTEX_SHADER,
        "#version 150\nuniform vec4 rect; out vec2 uv;"
        "void main(){ uv = vec2(gl_VertexID & 1, gl_VertexID >> 1);"
        " gl_Position = vec4(rect.xy + uv * rect.zw, 0, 1); }");
    GLuint frag = shader(GL_FRAGMENT_SHADER,
        "#version 150\nin vec2 uv; out vec4 result;"
        "uniform sampler2D image; uniform bool textured; uniform vec4 color;"
        "void main(){ result = textured ? texture(image, uv) : color; }");
    GLuint program = glCreateProgram();
    if (vert) glAttachShader(program, vert);
    if (frag) glAttachShader(program, frag);
    glLinkProgram(program);
    if (vert) glDeleteShader(vert);
    if (frag) glDeleteShader(frag);
    GLint ok;
    glGetProgramiv(program, GL_LINK_STATUS, &ok);
    struct Renderer *r = ok && vert && frag ? calloc(1, sizeof *r) : NULL;
    if (!r) {
        glDeleteProgram(program);
        return NULL;
    }
    r->program = program;
    r->rectangle = glGetUniformLocation(program, "rect");
    r->color = glGetUniformLocation(program, "color");
    r->textured = glGetUniformLocation(program, "textured");
    glGenVertexArrays(1, &r->vao);
    return r;
}

const char *smalt_renderer(void) {
    return (const char *)glGetString(GL_RENDERER);
}

void smalt_destroy(struct Renderer *r) {
    glDeleteVertexArrays(1, &r->vao);
    glDeleteProgram(r->program);
    free(r);
}

void smalt_begin(struct Renderer *r, int w, int h, float red, float green, float blue) {
    glViewport(0, 0, w, h);
    glDisable(GL_DEPTH_TEST);
    glDisable(GL_SCISSOR_TEST);
    glEnable(GL_BLEND);
    glBlendFunc(GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
    glClearColor(red, green, blue, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glUseProgram(r->program);
    glBindVertexArray(r->vao);
    glActiveTexture(GL_TEXTURE0);
}

void smalt_clip(int x, int y, int w, int h) {
    glEnable(GL_SCISSOR_TEST);
    glScissor(x, y, w, h);
}

GLuint smalt_upload(int w, int h, const void *pixels) {
    GLuint id;
    glGenTextures(1, &id);
    glBindTexture(GL_TEXTURE_2D, id);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
    glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
    glPixelStorei(GL_UNPACK_ROW_LENGTH, 0);
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_BGRA, GL_UNSIGNED_BYTE, pixels);
    if (glGetError() == GL_NO_ERROR) return id;
    glDeleteTextures(1, &id);
    return 0;
}

void smalt_release(GLuint id) {
    glDeleteTextures(1, &id);
}

void smalt_paint(struct Renderer *r, GLuint id, float x, float y, float w, float h,
                 float red, float green, float blue, float alpha) {
    glUniform4f(r->rectangle, x, y, w, h);
    glUniform4f(r->color, red * alpha, green * alpha, blue * alpha, alpha);
    glUniform1i(r->textured, id != 0);
    glBindTexture(GL_TEXTURE_2D, id);
    glDrawArrays(GL_TRIANGLE_STRIP, 0, 4);
}

void smalt_end(void) {
    glDisable(GL_SCISSOR_TEST);
    glBindVertexArray(0);
    glBindTexture(GL_TEXTURE_2D, 0);
    glUseProgram(0);
}
