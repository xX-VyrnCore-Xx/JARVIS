/* ADR-041 spike probe. Tries one forbidden-or-allowed thing and says what happened.
   Usage: probe write PATH | net PORT | dirfd_write FD NAME | fork N | nproc N */
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <unistd.h>

static int say(const char *mode, int ok, int err) {
  printf("RESULT %s %s errno=%d\n", mode, ok ? "ok" : "denied", ok ? 0 : err);
  return 0;
}

int main(int argc, char **argv) {
  if (argc < 3) return 2;
  const char *m = argv[1];
  if (!strcmp(m, "write")) {
    int fd = open(argv[2], O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (fd < 0) return say(m, 0, errno);
    (void)!write(fd, "x", 1);
    close(fd);
    return say(m, 1, 0);
  }
  if (!strcmp(m, "net")) {
    int s = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in a;
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_port = htons((unsigned short)atoi(argv[2]));
    inet_pton(AF_INET, "127.0.0.1", &a.sin_addr);
    if (connect(s, (struct sockaddr *)&a, sizeof a) < 0) return say(m, 0, errno);
    close(s);
    return say(m, 1, 0);
  }
  if (!strcmp(m, "dirfd_write") && argc >= 4) {
    int d = atoi(argv[2]);
    int fd = openat(d, argv[3], O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (fd < 0) return say(m, 0, errno);
    (void)!write(fd, "x", 1);
    close(fd);
    return say(m, 1, 0);
  }
  if (!strcmp(m, "home_write")) { /* the helper's own container: $HOME/NAME */
    const char *h = getenv("HOME");
    char path[1024];
    snprintf(path, sizeof path, "%s/%s", h ? h : "/nonexistent", argv[2]);
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (fd < 0) return say(m, 0, errno);
    close(fd);
    printf("HOME %s\n", path);
    return say(m, 1, 0);
  }
  if (!strcmp(m, "dirfd_read") && argc >= 4) {
    int d = atoi(argv[2]);
    int fd = openat(d, argv[3], O_RDONLY);
    if (fd < 0) return say(m, 0, errno);
    close(fd);
    return say(m, 1, 0);
  }
  if (!strcmp(m, "exec") && argc >= 3) { /* run a program as a child; says how it ended */
    pid_t p = fork();
    if (p == 0) {
      execv(argv[2], &argv[2]);
      _exit(127);
    }
    int st = 0;
    if (p < 0 || waitpid(p, &st, 0) < 0) return say(m, 0, errno);
    printf("RESULT exec exit=%d\n", WIFEXITED(st) ? WEXITSTATUS(st) : 128 + WTERMSIG(st));
    return 0;
  }
  if (!strcmp(m, "nproc")) {
    struct rlimit r = {(rlim_t)atoi(argv[2]), (rlim_t)atoi(argv[2])};
    setrlimit(RLIMIT_NPROC, &r);
    int made = 0;
    for (int i = 0; i < 200; i++) {
      pid_t p = fork();
      if (p == 0) { sleep(3); _exit(0); }
      if (p < 0) break;
      made++;
    }
    while (wait(NULL) > 0) {}
    printf("RESULT nproc made=%d\n", made);
    return 0;
  }
  return 2;
}
