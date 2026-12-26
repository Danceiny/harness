// Peak memory of a command in KB, on stderr. (Python cannot say: a child starts out counted with its parent's.)
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>
int main(int argc, char **argv) {
  pid_t child = fork();
  if (child == 0) { execv(argv[1], argv + 1); _exit(127); }
  int status; struct rusage used;
  wait4(child, &status, 0, &used);
  fprintf(stderr, "%ld\n", used.ru_maxrss);
  return WEXITSTATUS(status);
}
