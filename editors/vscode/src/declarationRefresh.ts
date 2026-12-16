/** Coalesce changes independently so parallel projects can use the same generations. */
export class DeclarationRefresh {
  private readonly generations = new Map<string, number>();
  private pending = new Set<string>();

  request(project: string, generation: number): boolean {
    if (!project || !Number.isSafeInteger(generation) || generation < 0
      || generation <= (this.generations.get(project) ?? -1)) { return false; }
    this.generations.set(project, generation);
    this.pending.add(project);
    return true;
  }

  take(): ReadonlySet<string> {
    const projects = this.pending;
    this.pending = new Set<string>();
    return projects;
  }

  remove(project: string): void {
    this.generations.delete(project);
    this.pending.add(project);
  }

  reset(): void {
    this.generations.clear();
    this.pending.clear();
  }
}
