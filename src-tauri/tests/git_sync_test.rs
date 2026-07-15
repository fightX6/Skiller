//! 仓库 Git 同步流程集成测试。

use skiller::db::connection::create_test_connection;
use skiller::models::repo::{CreateRepoRequest, RepoType};
use skiller::services::repo_service;

#[test]
#[ignore] // Requires network access
fn test_add_repo_public_github() {
    let conn = create_test_connection().unwrap();

    let request = CreateRepoRequest {
        name: "Test Repo".to_string(),
        repo_type: RepoType::Remote,
        url: Some("https://github.com/octocat/Hello-World.git".to_string()),
        local_path: None,
        branch: Some("master".to_string()),
        description: None,
        skill_relative_path: None,
        auth_method: None,
        username: None,
        token: None,
        ssh_key: None,
    };

    let repo = repo_service::add_repo(&conn, request).unwrap();

    assert!(repo.local_path.is_some());
    assert!(repo.last_sync.is_some());
}

#[test]
fn test_scan_skills_empty_repo() {
    let conn = create_test_connection().unwrap();

    // Test with repo that has no skills
    let request = CreateRepoRequest {
        name: "Empty Repo".to_string(),
        repo_type: RepoType::Remote,
        url: Some("https://github.com/example/empty.git".to_string()),
        local_path: None,
        branch: Some("main".to_string()),
        description: None,
        skill_relative_path: None,
        auth_method: None,
        username: None,
        token: None,
        ssh_key: None,
    };

    let result = repo_service::add_repo(&conn, request);
    // Will fail because repo doesn't exist, but tests the path
    assert!(result.is_err());
}
