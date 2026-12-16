import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';

interface ExecutableResolution {
  command: string;
  source: string;
  configuredPathMissing?: string;
}

const executableName = process.platform === 'win32' ? 'folio.exe' : 'folio';

/** Checks an executable candidate without treating a directory as a launchable file. */
async function isExecutableFile(candidate: string): Promise<boolean> {
  try {
    if (!(await fs.promises.stat(candidate)).isFile()) {
      return false;
    }
    await fs.promises.access(candidate, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

/** Resolves an explicit file or directory, then PATH, then the development build. */
export async function resolveExecutable(configuredPath: string, context: vscode.ExtensionContext): Promise<ExecutableResolution> {
  let configuredPathMissing: string | undefined;
  if (configuredPath) {
    if (!path.isAbsolute(configuredPath)) {
      throw new Error('folio.server.path must be an absolute executable or directory path.');
    }
    let candidate = configuredPath;
    try {
      if ((await fs.promises.stat(configuredPath)).isDirectory()) {
        candidate = path.join(configuredPath, executableName);
      }
    } catch {
      // An unavailable configured path does not prevent trying PATH.
    }
    if (await isExecutableFile(candidate)) {
      return { command: candidate, source: 'folio.server.path' };
    }
    configuredPathMissing = candidate;
  }

  const environmentPath = process.env.PATH ?? process.env.Path ?? '';
  for (const entry of environmentPath.split(path.delimiter)) {
    const directory = entry.trim().replace(/^"(.*)"$/, '$1');
    if (!directory) {
      continue;
    }
    const candidate = path.resolve(directory, executableName);
    if (await isExecutableFile(candidate)) {
      return { command: candidate, source: 'PATH', configuredPathMissing };
    }
  }

  if (context.extensionMode === vscode.ExtensionMode.Development) {
    const candidate = path.resolve(context.extensionPath, '..', '..', 'target', 'debug', executableName);
    if (await isExecutableFile(candidate)) {
      return { command: candidate, source: 'target/debug (extension development)', configuredPathMissing };
    }
  }

  const configuredHint = configuredPathMissing ? ` Configured path not found: ${configuredPathMissing}.` : '';
  const debugHint = context.extensionMode === vscode.ExtensionMode.Development
    ? ' Build folio-cli for the development fallback.'
    : '';
  throw new Error(`Folio executable not found in folio.server.path or PATH.${configuredHint}${debugHint}`);
}
