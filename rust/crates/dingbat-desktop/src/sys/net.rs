//! Placeholder: link_cable.nim's socket calls std and socket2 have no safe
//! form for (`selectWrite(fds, 0)` -> poll on one fd; Windows'
//! SO_EXCLUSIVEADDRUSE and exception-set select). Owner: bucket D4.
