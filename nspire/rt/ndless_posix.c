/* ndless_posix.c: the POSIX calls Rust's std links against that Ndless'
 * newlib lacks. Directories are real (over the OS's nuc_* syscalls); the
 * rest are things a calculator can't do (sockets, permissions, pipes) and
 * fail with ENOSYS, which std turns into an ordinary io::Error. */
#include <os.h>
#include <errno.h>
#include <fcntl.h>
#include <string.h>

/* ---- directories ------------------------------------------------------------ */
/* Rust's libc (newlib generic) expects { ino_t d_ino; u8 d_type; char d_name[256] }.
 * d_type 0 = DT_UNKNOWN makes std ask lstat for the file type. */

struct hn_dirent {
    unsigned short d_ino;
    unsigned char d_type;
    char d_name[256];
};

struct hn_dir {
    NUC_DIR *dir;
    struct hn_dirent ent;
};

void *hn_opendir(const char *path) __asm__("opendir");
void *hn_opendir(const char *path) {
    NUC_DIR *d = nuc_opendir(path);
    if (!d) { errno = ENOENT; return NULL; }
    struct hn_dir *h = malloc(sizeof *h);
    if (!h) { nuc_closedir(d); errno = ENOMEM; return NULL; }
    h->dir = d;
    return h;
}

struct hn_dirent *hn_readdir(void *dir) __asm__("readdir");
struct hn_dirent *hn_readdir(void *dir) {
    struct hn_dir *h = dir;
    struct nuc_dirent *e = nuc_readdir(h->dir);
    if (!e) return NULL;
    memset(&h->ent, 0, sizeof h->ent);
    strncpy(h->ent.d_name, e->d_name, sizeof h->ent.d_name - 1);
    /* "x.json.tns" is listed as "x.json": see the .tns layer below */
    size_t n = strlen(h->ent.d_name);
    if (n > 4 && strcmp(h->ent.d_name + n - 4, ".tns") == 0 && memchr(h->ent.d_name, '.', n - 4))
        h->ent.d_name[n - 4] = 0;
    return &h->ent;
}

/* ---- the .tns layer ----------------------------------------------------------- */
/* The OS only takes files named *.tns over USB, so data files travel as
 * "facts.json.tns". Opening or stat'ing a name that doesn't exist retries it
 * with ".tns" appended (linked with --wrap=open,--wrap=stat). */

int __real_open(const char *path, int flags, ...);
int __real_stat(const char *path, struct stat *st);

static const char *with_tns(const char *path, char *buf, size_t size) {
    size_t n = strlen(path);
    if (n + 5 > size) return NULL;
    memcpy(buf, path, n);
    memcpy(buf + n, ".tns", 5);
    return buf;
}

int __wrap_open(const char *path, int flags, int mode) {
    int fd = __real_open(path, flags, mode);
    if (fd < 0 && !(flags & O_CREAT)) {
        char buf[512];
        const char *alt = with_tns(path, buf, sizeof buf);
        if (alt) {
            int fd2 = __real_open(alt, flags, mode);
            if (fd2 >= 0) return fd2;
        }
    }
    return fd;
}

int __wrap_stat(const char *path, struct stat *st) {
    int r = __real_stat(path, st);
    if (r < 0) {
        char buf[512];
        const char *alt = with_tns(path, buf, sizeof buf);
        if (alt && __real_stat(alt, st) == 0) return 0;
    }
    return r;
}

/* The OS's mkdir fails without setting errno, so std's create_dir_all can't tell
 * "already there" (fine) from "parent missing" (make it first): work the
 * errno out from what exists. */
int __real_mkdir(const char *path, mode_t mode);
int __wrap_mkdir(const char *path, mode_t mode) {
    errno = 0; /* left alone by the OS: a stale value would read as its answer */
    int r = __real_mkdir(path, mode);
    if (r == 0 || errno != 0) return r;
    struct stat st;
    if (__real_stat(path, &st) == 0) { errno = EEXIST; return -1; }
    char parent[512];
    size_t n = strlen(path);
    if (n >= sizeof parent) { errno = ENAMETOOLONG; return -1; }
    memcpy(parent, path, n + 1);
    while (n > 0 && parent[n - 1] == '/') parent[--n] = 0;
    char *slash = strrchr(parent, '/');
    if (slash && slash != parent) {
        *slash = 0;
        if (__real_stat(parent, &st) != 0) { errno = ENOENT; return -1; }
    }
    errno = EIO;
    return -1;
}

int hn_closedir(void *dir) __asm__("closedir");
int hn_closedir(void *dir) {
    struct hn_dir *h = dir;
    int r = nuc_closedir(h->dir);
    free(h);
    return r;
}

/* No links on the calculator's file system: lstat is stat. */
int __wrap_stat(const char *path, struct stat *st);
int lstat(const char *path, struct stat *st) { return __wrap_stat(path, st); }

/* ---- memory ------------------------------------------------------------------ */
/* Only std's System allocator reaches this (Rust programs here use
 * ndless-rt's allocator). An over-aligned block couldn't be given to free(),
 * so refuse it instead: the caller sees an allocation failure. */
void *memalign(size_t align, size_t size) {
    if (align <= 8) return malloc(size);
    errno = ENOMEM;
    return NULL;
}

/* ---- files: no-ops that are true on this file system --------------------------- */
int fsync(int fd) { (void)fd; return 0; }
int chmod(const char *p, mode_t m) { (void)p; (void)m; return 0; }
int fchmod(int fd, mode_t m) { (void)fd; (void)m; return 0; }

/* ---- not available -------------------------------------------------------------- */
#define NOSYS(decl) decl { errno = ENOSYS; return -1; }

NOSYS(int ftruncate(int fd, off_t len))
NOSYS(int chown(const char *p, uid_t u, gid_t g))
NOSYS(int fchown(int fd, uid_t u, gid_t g))
NOSYS(int lchown(const char *p, uid_t u, gid_t g))
NOSYS(int chroot(const char *p))
NOSYS(int symlink(const char *a, const char *b))
NOSYS(ssize_t readlink(const char *p, char *b, size_t n))
NOSYS(int mkfifo(const char *p, mode_t m))
NOSYS(int pipe(int fds[2]))
NOSYS(int dup2(int a, int b))
NOSYS(ssize_t pread(int fd, void *b, size_t n, off_t o))
NOSYS(ssize_t pwrite(int fd, const void *b, size_t n, off_t o))
NOSYS(int poll(void *fds, unsigned long n, int t))
NOSYS(int ioctl(int fd, unsigned long r, ...))
NOSYS(int gethostname(char *n, size_t l))
NOSYS(int nanosleep(const void *a, void *b))
NOSYS(int socket(int a, int b, int c))
NOSYS(int socketpair(int a, int b, int c, int *d))
NOSYS(int bind(int s, const void *a, unsigned l))
NOSYS(int connect(int s, const void *a, unsigned l))
NOSYS(int listen(int s, int n))
NOSYS(int accept(int s, void *a, unsigned *l))
NOSYS(int shutdown(int s, int h))
NOSYS(int getsockname(int s, void *a, unsigned *l))
NOSYS(int getpeername(int s, void *a, unsigned *l))
NOSYS(int getsockopt(int s, int lv, int n, void *v, unsigned *l))
NOSYS(int setsockopt(int s, int lv, int n, const void *v, unsigned l))
NOSYS(ssize_t send(int s, const void *b, size_t n, int f))
NOSYS(ssize_t sendto(int s, const void *b, size_t n, int f, const void *a, unsigned l))
NOSYS(ssize_t recv(int s, void *b, size_t n, int f))
NOSYS(ssize_t recvfrom(int s, void *b, size_t n, int f, void *a, unsigned *l))

int getppid(void) { return 1; }

int getaddrinfo(const char *n, const char *s, const void *h, void **r) {
    (void)n; (void)s; (void)h; (void)r;
    return -1; /* EAI_* : no network */
}
void freeaddrinfo(void *r) { (void)r; }
const char *gai_strerror(int e) { (void)e; return "no network on the calculator"; }
