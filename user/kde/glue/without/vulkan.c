/* Vulkan without any driver, which is what KWin finds on Minux. */

#include <stdlib.h>
#include <string.h>
#include <vulkan/vulkan.h>

static VkResult
create_instance(const VkInstanceCreateInfo *info, const VkAllocationCallbacks *allocator,
                VkInstance *instance)
{
	return VK_ERROR_INCOMPATIBLE_DRIVER;
}

static PFN_vkVoidFunction
get_function(VkInstance instance, const char *name)
{
	return strcmp(name, "vkCreateInstance") ? 0 : (PFN_vkVoidFunction)create_instance;
}

/* In place of `dlsym`, with which KWin's headers look for the first function. */
void *
minux_find_in_vulkan(void *library, const char *name)
{
	return strcmp(name, "vkGetInstanceProcAddr") ? 0 : (void *)get_function;
}

/* The headers name these two directly. Nothing calls them. */

void
vkGetPhysicalDeviceFormatProperties2(VkPhysicalDevice device, VkFormat format,
                                     VkFormatProperties2 *properties)
{
	abort();
}

VkResult
vkGetPhysicalDeviceImageFormatProperties2(VkPhysicalDevice device,
                                          const VkPhysicalDeviceImageFormatInfo2 *info,
                                          VkImageFormatProperties2 *properties)
{
	return VK_ERROR_FORMAT_NOT_SUPPORTED;
}
