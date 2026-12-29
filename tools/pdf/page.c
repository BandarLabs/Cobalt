// One page per invocation. stdin is an open, seekable PDF. No pathname or URL
// from a document or application is accepted on the command line.
#include <mupdf/fitz.h>
#include <mupdf/pdf.h>
#include <limits.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <unistd.h>
#ifdef __linux__
#include <sys/prctl.h>
#include <grp.h>
#endif

static void put32(uint32_t v) {
    putchar(v >> 24); putchar(v >> 16); putchar(v >> 8); putchar(v);
}

int main(int argc, char **argv) {
    if (argc != 6 && argc != 10) return 1;
    int page = atoi(argv[1]), w = atoi(argv[2]), h = atoi(argv[3]);
    int pane = atoi(argv[4]), rgb = atoi(argv[5]);
    if (page < 0 || w <= 0 || h <= 0 || w > 4096 || h > 4096 ||
        pane < 0 || pane > 4 || (int64_t)w*h*(rgb ? 3 : 1) > 4194288) return 1;
    alarm(12);
#ifdef __linux__
    struct rlimit cap = {128*1024*1024, 128*1024*1024};
    if (setrlimit(RLIMIT_AS, &cap) || prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)) return 1;
    if (geteuid() == 0 && (setgroups(0, NULL) || setgid(65534) || setuid(65534))) return 1;
#endif
    fz_context *ctx = fz_new_context(NULL, NULL, 16*1024*1024);
    if (!ctx) return 1;
    int result = 1;
    fz_var(result);
    fz_try(ctx) {
        fz_stream *stream = fz_open_file_ptr_no_close(ctx, stdin);
        pdf_document *doc = pdf_open_document_with_stream(ctx, stream);
        if (pdf_needs_password(ctx,doc)) return 3;
        int count = pdf_count_pages(ctx,doc);
        if (page >= count || count <= 0) return 4;
        pdf_page *p = pdf_load_page(ctx,doc,page);
        fz_rect box = pdf_bound_page(ctx,p,FZ_CROP_BOX);
        float dx = box.x1-box.x0, dy = box.y1-box.y0;
        if (!isfinite(dx) || !isfinite(dy) || dx < 1 || dy < 1 || dx > 1e6 || dy > 1e6) return 1;
        // Apply the requested region in the page's rotated coordinate space.
        // Only its screen-sized pixmap is allocated, even for a narrow column.
        if (argc == 10) {
            int l = atoi(argv[6]), t = atoi(argv[7]), r = atoi(argv[8]), b = atoi(argv[9]);
            if (pane || l < 0 || t < 0 || l >= r || t >= b || r > 10000 || b > 10000) return 1;
            box.x0 += dx * l / 10000;
            box.y0 += dy * t / 10000;
            dx *= (r-l) / 10000.0f;
            dy *= (b-t) / 10000.0f;
        }
        // Four overlapping windows in column order, with no seam between them.
        float scale = fminf(w/dx,h/dy) * (pane ? 1.90f : 1.0f);
        int width = fminf(w,ceilf(dx*scale)), height = fminf(h,ceilf(dy*scale));
        float across = fmaxf(0, dx*scale-width), down = fmaxf(0, dy*scale-height);
        float left = pane > 2 ? across : 0;
        float top = pane == 2 || pane == 4 ? down : 0;
        // If one axis fits, advance along the other on every turn.
        if (pane && (down < 1 || across < 1)) {
            left = across * (pane-1) / 3;
            top = down * (pane-1) / 3;
        }
        fz_matrix m = {scale,0,0,scale,-box.x0*scale-left,-box.y0*scale-top};
        fz_pixmap *pix = fz_new_pixmap(ctx, rgb ? fz_device_rgb(ctx) : fz_device_gray(ctx),width,height,NULL,0);
        fz_clear_pixmap_with_value(ctx,pix,255);
        fz_device *dev = fz_new_draw_device(ctx,fz_identity,pix);
        pdf_run_page(ctx,p,dev,m,NULL);
        fz_close_device(ctx,dev);
        put32(count); put32(width); put32(height); put32(rgb ? 3 : 1);
        for(int y=0;y<height;y++)
            if(fwrite(pix->samples+y*pix->stride,1,width*pix->n,stdout)!=(size_t)width*pix->n) return 1;
        result = fflush(stdout) != 0;
        // The process exits here, releasing the document and all its caches.
    } fz_catch(ctx) { result = 1; }
    return result;
}
