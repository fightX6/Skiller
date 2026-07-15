// 仓库管理 Tauri IPC 客户端。

import { invoke } from './tauri'
import type { Repo, CreateRepoRequest, UpdateRepoRequest } from '../types'

export interface ImportableSkill {
  name: string
  path: string
  description?: string
}

export interface RepoSkillCount {
  repo_id: string
  count: number
}

export const repoApi = {
  /** 获取全部远程与本地仓库。 */
  list: async (): Promise<Repo[]> => {
    return await invoke('get_repos')
  },
  
  /** 添加远程仓库或直接纳管已有本地仓库。 */
  add: async (request: CreateRepoRequest): Promise<Repo> => {
    return await invoke('add_repo', { request })
  },
  
  update: async (request: UpdateRepoRequest): Promise<Repo> => {
    return await invoke('update_repo', { request })
  },
  
  delete: async (id: string): Promise<void> => {
    return await invoke('delete_repo', { id })
  },
  
  refresh: async (id: string, requestId: string): Promise<void> => {
    return await invoke('refresh_repo', { id, requestId })
  },

  repair: async (id: string, requestId: string): Promise<void> => {
    return await invoke('repair_repo', { id, requestId })
  },

  listSkills: async (repoId: string): Promise<ImportableSkill[]> => {
    return await invoke('list_repo_skills', { repoId })
  },

  getSkillCount: async (repoId: string): Promise<number> => {
    return await invoke('get_repo_skill_count', { repoId })
  },

  getSkillCounts: async (repoIds: string[]): Promise<RepoSkillCount[]> => {
    return await invoke('get_repo_skill_counts', { repoIds })
  }
}
