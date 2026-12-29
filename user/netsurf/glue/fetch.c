/* NetSurf only shows what curl says, and that is the same for everything that can go wrong
 * with a connection. These take the place of two functions of curl, and add the reason. */

#include <stdio.h>
#include <string.h>

#include <curl/curl.h>

/* Why the last fetch failed, as an errno, or 0. */
static long reason;

CURLMsg *netsurf_info_read(CURLM *all, int *left);
const char *netsurf_strerror(CURLcode code);

CURLMsg *
netsurf_info_read(CURLM *all, int *left)
{
	CURLMsg *message = curl_multi_info_read(all, left);

	/* NetSurf asks for the text of this one before it reads the next. */
	reason = 0;
	if (message != NULL && message->msg == CURLMSG_DONE)
		curl_easy_getinfo(message->easy_handle, CURLINFO_OS_ERRNO, &reason);
	return message;
}

const char *
netsurf_strerror(CURLcode code)
{
	static char text[256];

	if (code != CURLE_COULDNT_CONNECT || reason == 0)
		return curl_easy_strerror(code);
	snprintf(text, sizeof text, "%s: %s", curl_easy_strerror(code), strerror((int)reason));
	return text;
}
