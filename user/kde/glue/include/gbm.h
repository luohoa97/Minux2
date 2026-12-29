/* Stands in for Mesa's buffers on a graphics card. There is none, so there are no buffers. */
#pragma once

#include <stdint.h>

struct gbm_device;
struct gbm_bo;
union gbm_bo_handle {
	void *ptr;
	uint32_t u32;
	uint64_t u64;
};

enum gbm_bo_flags {
	GBM_BO_USE_SCANOUT = 1 << 0,
	GBM_BO_USE_CURSOR = 1 << 1,
	GBM_BO_USE_RENDERING = 1 << 2,
	GBM_BO_USE_WRITE = 1 << 3,
	GBM_BO_USE_LINEAR = 1 << 4,
};
enum gbm_bo_transfer_flags {
	GBM_BO_TRANSFER_READ = 1 << 0,
	GBM_BO_TRANSFER_WRITE = 1 << 1,
	GBM_BO_TRANSFER_READ_WRITE = GBM_BO_TRANSFER_READ | GBM_BO_TRANSFER_WRITE,
};

static inline struct gbm_device *gbm_create_device(int fd) { return 0; }
static inline void gbm_device_destroy(struct gbm_device *device) {}
static inline int gbm_device_get_fd(struct gbm_device *device) { return -1; }
static inline struct gbm_bo *gbm_bo_create(struct gbm_device *device, uint32_t width, uint32_t height, uint32_t format, uint32_t flags) { return 0; }
static inline struct gbm_bo *gbm_bo_create_with_modifiers(struct gbm_device *device, uint32_t width, uint32_t height, uint32_t format, const uint64_t *modifiers, const unsigned int count) { return 0; }
static inline struct gbm_bo *gbm_bo_create_with_modifiers2(struct gbm_device *device, uint32_t width, uint32_t height, uint32_t format, const uint64_t *modifiers, const unsigned int count, uint32_t flags) { return 0; }
static inline void gbm_bo_destroy(struct gbm_bo *bo) {}
static inline uint32_t gbm_bo_get_width(struct gbm_bo *bo) { return 0; }
static inline uint32_t gbm_bo_get_height(struct gbm_bo *bo) { return 0; }
static inline uint32_t gbm_bo_get_format(struct gbm_bo *bo) { return 0; }
static inline uint64_t gbm_bo_get_modifier(struct gbm_bo *bo) { return 0; }
static inline int gbm_bo_get_plane_count(struct gbm_bo *bo) { return 0; }
static inline uint32_t gbm_bo_get_offset(struct gbm_bo *bo, int plane) { return 0; }
static inline uint32_t gbm_bo_get_stride_for_plane(struct gbm_bo *bo, int plane) { return 0; }
static inline int gbm_bo_get_fd(struct gbm_bo *bo) { return -1; }
static inline int gbm_bo_get_fd_for_plane(struct gbm_bo *bo, int plane) { return -1; }
static inline void *gbm_bo_map(struct gbm_bo *bo, uint32_t x, uint32_t y, uint32_t width, uint32_t height, uint32_t flags, uint32_t *stride, void **data) { return 0; }
static inline void gbm_bo_unmap(struct gbm_bo *bo, void *data) {}
