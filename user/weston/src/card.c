/* The screen as something that the graphics card draws to.
 *
 * Weston's OpenGL renderer draws to a picture that is on the card. The driver of the screen
 * gets a capability for that, and shows it from there. The pictures of programs come here the
 * same way, so nothing gets copied to memory and back. */

#include "config.h"

#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES2/gl2.h>
#include <GLES2/gl2ext.h>
#include <gbm.h>

#include <libweston/libweston.h>

#include "libweston-internal.h"
#include "linux-dmabuf.h"
#include "pixel-formats.h"
#include "renderer-gl/gl-renderer.h"
#include "shared/helpers.h"
#include "shared/weston-drm-fourcc.h"

#include "card.h"

#define CARD "/dev/dri/renderD128"

/* Hands a picture to the driver of the screen. Returns its number there, or 0. */
uint32_t minux_take(int file);
/* Shows such a picture, or what changed in it. */
bool minux_show_picture(uint32_t number, int width, int height, const pixman_box32_t *changed);
/* The screen shows another one now. */
void minux_forget_picture(uint32_t number);

static struct {
	PFNEGLCREATEIMAGEKHRPROC create_image;
	PFNEGLDESTROYIMAGEKHRPROC destroy_image;
	PFNGLEGLIMAGETARGETTEXTURE2DOESPROC image_to_texture;
} functions;

bool
card_set_up(struct weston_compositor *compositor)
{
	const struct pixel_format_info *formats[] = {
		pixel_format_get_info(DRM_FORMAT_XRGB8888),
	};
	struct gl_renderer_display_options options = {
		.egl_platform = EGL_PLATFORM_GBM_KHR,
		.formats = formats,
		.formats_count = ARRAY_LENGTH(formats),
	};
	struct gbm_device *device;
	/* It's only there for programs that may use a card, and if there is one. It stays open
	 * for good. */
	int file = open(CARD, O_RDWR | O_CLOEXEC);

	if (file < 0)
		return false;
	device = gbm_create_device(file);
	if (!device)
		goto err_file;
	options.egl_native_display = device;
	if (weston_compositor_init_renderer(compositor, WESTON_RENDERER_GL, &options.base) < 0)
		goto err_device;
	functions.create_image = (void *)eglGetProcAddress("eglCreateImageKHR");
	functions.destroy_image = (void *)eglGetProcAddress("eglDestroyImageKHR");
	functions.image_to_texture = (void *)eglGetProcAddress("glEGLImageTargetTexture2DOES");
	if (compositor->renderer->dmabuf_alloc &&
	    compositor->renderer->create_renderbuffer_dmabuf && functions.create_image &&
	    functions.destroy_image && functions.image_to_texture)
		return true;
	compositor->renderer->destroy(compositor);

err_device:
	gbm_device_destroy(device);
err_file:
	close(file);
	weston_log("Can't draw with the graphics card, so the CPU does it.\n");
	return false;
}

static bool
make_framebuffer(struct card_picture *picture, const struct dmabuf_attributes *memory)
{
	const EGLint settings[] = {
		EGL_WIDTH, memory->width,
		EGL_HEIGHT, memory->height,
		EGL_LINUX_DRM_FOURCC_EXT, memory->format,
		EGL_DMA_BUF_PLANE0_FD_EXT, memory->fd[0],
		EGL_DMA_BUF_PLANE0_OFFSET_EXT, memory->offset[0],
		EGL_DMA_BUF_PLANE0_PITCH_EXT, memory->stride[0],
		EGL_NONE,
	};
	EGLDisplay display = eglGetCurrentDisplay();
	EGLImageKHR image = functions.create_image(display, EGL_NO_CONTEXT,
						   EGL_LINUX_DMA_BUF_EXT, NULL, settings);
	bool works;

	if (image == EGL_NO_IMAGE_KHR)
		return false;
	glGenTextures(1, &picture->texture);
	glBindTexture(GL_TEXTURE_2D, picture->texture);
	functions.image_to_texture(GL_TEXTURE_2D, image);
	glBindTexture(GL_TEXTURE_2D, 0);
	/* The texture keeps it. */
	functions.destroy_image(display, image);

	glGenFramebuffers(1, &picture->framebuffer);
	glBindFramebuffer(GL_FRAMEBUFFER, picture->framebuffer);
	glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D,
			       picture->texture, 0);
	works = glCheckFramebufferStatus(GL_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;
	if (works) {
		/* Something else may have been in that memory. */
		glClearColor(0, 0, 0, 1);
		glClear(GL_COLOR_BUFFER_BIT);
	}
	glBindFramebuffer(GL_FRAMEBUFFER, 0);
	return works;
}

static bool
make_picture(struct weston_output *base, struct card_picture *picture, int width, int height)
{
	struct weston_renderer *renderer = base->compositor->renderer;
	const uint64_t any = DRM_FORMAT_MOD_INVALID;
	struct linux_dmabuf_memory *memory = renderer->dmabuf_alloc(
		renderer, width, height, DRM_FORMAT_XRGB8888, &any, 1);

	if (!memory)
		return false;
	picture->renderbuffer =
		renderer->create_renderbuffer_dmabuf(base, memory, NULL, NULL);
	if (!picture->renderbuffer) {
		memory->destroy(memory);
		return false;
	}
	/* From here on, the renderbuffer has the memory. */
	pixman_region32_init(&picture->changed);
	picture->number = minux_take(memory->attributes->fd[0]);
	return picture->number != 0 && make_framebuffer(picture, memory->attributes);
}

void
card_free_pictures(struct weston_output *base, struct card_output *output)
{
	for (int i = 0; i < CARD_PICTURES; i++) {
		struct card_picture *picture = &output->pictures[i];

		if (picture->framebuffer)
			glDeleteFramebuffers(1, &picture->framebuffer);
		if (picture->texture)
			glDeleteTextures(1, &picture->texture);
		if (picture->number)
			minux_forget_picture(picture->number);
		if (!picture->renderbuffer)
			continue;
		base->compositor->renderer->destroy_renderbuffer(picture->renderbuffer);
		pixman_region32_fini(&picture->changed);
	}
	memset(output, 0, sizeof *output);
}

bool
card_make_pictures(struct weston_output *base, struct card_output *output, int width,
		   int height)
{
	for (int i = 0; i < CARD_PICTURES; i++)
		if (!make_picture(base, &output->pictures[i], width, height)) {
			card_free_pictures(base, output);
			return false;
		}
	return true;
}

bool
card_enable(struct weston_output *base, struct card_output *output, int width, int height)
{
	const struct weston_renderer *renderer = base->compositor->renderer;
	const struct gl_renderer_fbo_options options = {
		.fb_size = { .width = width, .height = height },
		.area = { .width = width, .height = height },
	};

	if (renderer->gl->output_fbo_create(base, &options) < 0)
		return false;
	if (card_make_pictures(base, output, width, height))
		return true;
	renderer->gl->output_destroy(base);
	return false;
}

void
card_disable(struct weston_output *base, struct card_output *output)
{
	card_free_pictures(base, output);
	base->compositor->renderer->gl->output_destroy(base);
}

static void
fill(uint32_t color, int x, int y, int width)
{
	glScissor(x, y, width, 1);
	glClearColor((color >> 16 & 0xff) / 255.0f, (color >> 8 & 0xff) / 255.0f,
		     (color & 0xff) / 255.0f, 1);
	glClear(GL_COLOR_BUFFER_BIT);
}

/* Draws every run of pixels with the same color. It's small, and has only two of them. */
static void
draw_cursor(const uint32_t *colors, const pixman_box32_t *place)
{
	int width = place->x2 - place->x1;

	glEnable(GL_SCISSOR_TEST);
	for (int y = place->y1; y < place->y2; y++, colors += width)
		for (int start = 0, end; start < width; start = end) {
			for (end = start + 1; end < width && colors[end] == colors[start];)
				end++;
			if (colors[start])
				fill(colors[start], place->x1 + start, y, end - start);
		}
	glDisable(GL_SCISSOR_TEST);
}

/* Weston only draws where there is a window or a background. Without one, the old picture
 * would stay there. */
static void
clear(pixman_region32_t *region)
{
	pixman_box32_t *boxes;
	int count;

	boxes = pixman_region32_rectangles(region, &count);
	glEnable(GL_SCISSOR_TEST);
	glClearColor(0, 0, 0, 1);
	for (int i = 0; i < count; i++) {
		glScissor(boxes[i].x1, boxes[i].y1, boxes[i].x2 - boxes[i].x1,
			  boxes[i].y2 - boxes[i].y1);
		glClear(GL_COLOR_BUFFER_BIT);
	}
	glDisable(GL_SCISSOR_TEST);
}

bool
card_repaint(struct weston_output *base, struct card_output *output, pixman_region32_t *damage,
	     const uint32_t *cursor, const pixman_box32_t *place)
{
	struct card_picture *picture = &output->pictures[output->next];
	const struct weston_mode *mode = base->current_mode;
	const pixman_box32_t all = { 0, 0, mode->width, mode->height };

	for (int i = 0; i < CARD_PICTURES; i++)
		pixman_region32_union(&output->pictures[i].changed,
				      &output->pictures[i].changed, damage);
	glBindFramebuffer(GL_FRAMEBUFFER, picture->framebuffer);
	clear(&picture->changed);
	pixman_region32_clear(&picture->changed);
	base->compositor->renderer->repaint_output(base, damage, picture->renderbuffer);
	if (cursor) {
		glBindFramebuffer(GL_FRAMEBUFFER, picture->framebuffer);
		draw_cursor(cursor, place);
	}
	glBindFramebuffer(GL_FRAMEBUFFER, 0);
	/* The card does everything in order, and the screen comes after this. */
	glFlush();
	output->next = (output->next + 1) % CARD_PICTURES;
	return minux_show_picture(picture->number, mode->width, mode->height, &all);
}

uint32_t *
card_read(struct card_output *output, int width, int height)
{
	int last = (output->next + CARD_PICTURES - 1) % CARD_PICTURES;
	uint32_t *pixels = malloc((size_t)width * height * sizeof *pixels);

	if (!pixels)
		return NULL;
	glBindFramebuffer(GL_FRAMEBUFFER, output->pictures[last].framebuffer);
	glPixelStorei(GL_PACK_ALIGNMENT, 4);
	glReadPixels(0, 0, width, height, GL_BGRA_EXT, GL_UNSIGNED_BYTE, pixels);
	glBindFramebuffer(GL_FRAMEBUFFER, 0);
	return pixels;
}
