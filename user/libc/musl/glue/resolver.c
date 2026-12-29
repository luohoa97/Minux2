/* Programs ask the network service for addresses, and it only answers that. Other questions
   to a name server, such as for a domain's mail server, stay without an answer. */

#include <errno.h>
#include <netdb.h>
#include <resolv.h>

int res_init(void) { return 0; }

int res_query(const char *name, int class, int type, unsigned char *answer, int length) {
    h_errno = NO_RECOVERY;
    return -1;
}

int res_search(const char *name, int class, int type, unsigned char *answer, int length) {
    return res_query(name, class, type, answer, length);
}
