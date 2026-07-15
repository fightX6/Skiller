// 仓库状态管理的兼容性与刷新动作测试。

import { beforeEach, describe, expect, it } from 'vitest'
import type { Repo } from '../types'
import { useRepositoryStore } from './repositoryStore'

/** 创建测试仓库实体。 */
function createRepo(overrides: Partial<Repo> = {}): Repo {
  return {
    id: 'repo-1',
    name: 'Demo Repo',
    url: 'https://example.com/demo.git',
    local_path: '/tmp/demo-repo',
    branch: 'main',
    last_sync: null,
    is_builtin: false,
    created_at: '2026-04-08T00:00:00Z',
    updated_at: '2026-04-08T00:00:00Z',
    description: 'demo',
    skill_relative_path: 'skills/demo',
    auth_method: 'ssh',
    username: null,
    token: null,
    ssh_key: '~/.ssh/id_rsa',
    repo_type: 'remote',
    ...overrides,
  }
}

describe('repositoryStore', () => {
  beforeEach(() => {
    useRepositoryStore.setState({
      repositories: [],
      selectedRepositoryId: null,
      repositorySkills: [],
      searchKeyword: '',
      viewMode: 'card',
      loading: false,
      error: null,
      cloningRepository: false,
      cloneProgress: null,
      syncingRepositoryIds: [],
      lastSyncActions: {},
    })
  })

  it('preserves existing optional repository fields after sync completion', () => {
    useRepositoryStore.setState({
      repositories: [createRepo()],
      syncingRepositoryIds: ['repo-1'],
    })

    useRepositoryStore.getState().markRepositorySyncCompleted(
      createRepo({
        local_path: null,
        skill_relative_path: undefined,
        description: undefined,
        auth_method: undefined,
        ssh_key: undefined,
        last_sync: '2026-04-08T12:00:00Z',
        updated_at: '2026-04-08T12:00:00Z',
      }),
    )

    const [repo] = useRepositoryStore.getState().repositories

    expect(repo.skill_relative_path).toBe('skills/demo')
    expect(repo.local_path).toBe('/tmp/demo-repo')
    expect(repo.description).toBe('demo')
    expect(repo.auth_method).toBe('ssh')
    expect(repo.ssh_key).toBe('~/.ssh/id_rsa')
    expect(repo.last_sync).toBe('2026-04-08T12:00:00Z')
    expect(useRepositoryStore.getState().syncingRepositoryIds).toEqual([])
  })

  it('records why a local repository skipped remote synchronization', () => {
    useRepositoryStore.setState({
      repositories: [createRepo({ repo_type: 'local' })],
      syncingRepositoryIds: ['repo-1'],
    })

    useRepositoryStore.getState().markRepositorySyncCompleted(
      createRepo({ repo_type: 'local' }),
      'scanned_only_dirty_worktree',
    )

    expect(useRepositoryStore.getState().lastSyncActions['repo-1'])
      .toBe('scanned_only_dirty_worktree')
  })
})
