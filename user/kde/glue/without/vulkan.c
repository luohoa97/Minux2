/* KWin's Vulkan headers name these two directly. Nothing calls them, because no Vulkan driver is
 * ever found. */

#include <stdlib.h>
#include <vulkan/vulkan.h>

void vkGetPhysicalDeviceFormatProperties2(VkPhysicalDevice device, VkFormat format,
                                          VkFormatProperties2 *properties)
{
	abort();
}

VkResult vkGetPhysicalDeviceImageFormatProperties2(VkPhysicalDevice device,
                                                   const VkPhysicalDeviceImageFormatInfo2 *info,
                                                   VkImageFormatProperties2 *properties)
{
	return VK_ERROR_FORMAT_NOT_SUPPORTED;
}
